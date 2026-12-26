//! `check.run`: a self-test in the workspace (M2 contract L9, design 0013).
//!
//! The executor (`crate::check`) knows nothing of workspaces. This file is
//! the other half: what is refused before anything starts, the bench that
//! stands for "the target of this workspace", and the job the run lives in.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use sysemble_api::{
    definitions_of_cell, matrix_verdict, About, ApiError, AuditStep, CheckDefinition, CheckResult,
    CheckRunParams, CheckRunStarted, ErrorCode, MatrixCellResult, MatrixSetting, Protection,
    Reason, Tally, TargetDefinition, Verdict, COPY_MAX_BYTES,
};

use super::audit_looks::AtShared;
use super::audits::LooksAhead;
use super::peers::{check_v2_peer_refusal, peer_step_refusal, PeerGate};
use super::probe_gate::no_checker_for_a_probe;
use super::Supervisor;
use crate::artifacts;
use crate::audit::Look;
use crate::check::bench::{not_here, Bench, Rig};
use crate::check::site::{Site, SiteBench};
use crate::check::{exit_code_of, Executor, RigExecutor, WallClock};
use crate::jobs::{HostJobContext, Judged};
use crate::target::change::{ClockChange, Probe};
use crate::target::driver::{ProbedKind, PROBE_FILES_MAX};
use crate::target::peer::room::Stage;
use crate::target::reach::{self, Reach, Reaching};
use crate::target::recognize::Recognizer;
use crate::target::roster::Roster;
use crate::target::screen::LastReading;
use crate::target::service::Target;
use crate::target::store::{MadeBy, TargetStore};

/// A `check/v1` has one target, and it is `main` (contract N9).
const MAIN: &str = sysemble_api::DEFAULT_TARGET_NAME;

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
    let yaml: serde_yaml::Value =
        serde_yaml::from_slice(text).map_err(|error| unparsable(&error))?;
    // The order of the matrix's keys is the order its cells are made in
    // (contract N10); the plain data below keeps maps sorted, so it is
    // taken from the text first.
    let order: Vec<String> = yaml
        .get("matrix")
        .and_then(serde_yaml::Value::as_mapping)
        .map(|matrix| {
            matrix
                .keys()
                .filter_map(|key| key.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    let data: serde_json::Value =
        serde_json::to_value(&yaml).map_err(|error| unparsable(&error))?;
    let mut definition: CheckDefinition =
        serde_json::from_value(data).map_err(|error| unparsable(&error))?;
    definition
        .matrix
        .0
        .sort_by_key(|(key, _)| order.iter().position(|written| written == key));
    Ok(definition)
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
        if definition.is_v2() {
            return self.check_run_v2(&name, &record, definition, params, session);
        }
        let Some(target_path) = definition.v1_target() else {
            return Err(ApiError::invalid("target: missing"));
        };
        if !sysemble_api::is_work_relative_path(target_path) {
            return Err(ApiError::invalid(format!(
                "target: `{target_path}` must be a path under /work (not absolute, no `..`)"
            )));
        }
        let target_text = self.read_definition(&record.repo.host, target_path)?;
        let target = self.definition_for_here(&target_text)?;
        if target.is_workspace() {
            return Err(super::states::only_for_a_verdict());
        }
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
        let alone = BTreeMap::from([(MAIN.to_string(), target.clone())]);
        if let Some(error) = no_checker_for_a_probe(PeerGate::CheckRun, &definition, &alone) {
            return Err(error);
        }
        if target.is_peer() {
            if let Some(error) = peer_step_refusal(
                PeerGate::CheckRun,
                &definition,
                &target,
                self.reads_screens(),
            ) {
                return Err(error);
            }
        }
        let repeat = params.repeat.unwrap_or_else(|| definition.repeat());

        // The files the two definitions refer to, as the workspace sees them.
        let sources: Vec<&str> = definition.referenced_files();
        let files: Vec<String> = target
            .referenced_files()
            .into_iter()
            .chain(sources.iter().copied())
            .map(str::to_string)
            .collect();
        self.probe_check_files(&name, session, files, &sources, target.is_peer())?;
        if let Some(local) = target.local_image() {
            self.local_images
                .look(local)
                .map_err(super::installs::unusable)?;
        }
        if target.is_peer() {
            let main = target.local_image().is_none().then_some(&target.image);
            let sticks = target.disks.iter().filter_map(|disk| disk.image.as_ref());
            for image in main.into_iter().chain(sticks) {
                let file = artifacts::open_plain(std::path::Path::new(&record.repo.host), image)
                    .map_err(|error| {
                        ApiError::new(
                            ErrorCode::SysembleNotFound,
                            format!("`{image}` (under /work) cannot be read: {error}"),
                        )
                    })?;
                crate::target::peer::clone::check_image_file(&file, image)
                    .map_err(|refusal| ApiError::invalid(refusal.0))?;
            }
        }

        // A target an agent made, or has put work into, is not replaced.
        let made_by = self.with_target(Some(&name), Some(MAIN), session, KIND, |target, _| {
            target.made_by()
        })?;
        if made_by == Some(MadeBy::Agent) {
            return Err(ApiError::new(
                ErrorCode::SysembleBusy,
                format!(
                    "workspace `{name}` has a target that a self-test did not leave there; a check starts from a new one and will not remove this one"
                ),
            )
            .with_next(format!("remove it first: sysemble target down {name}")));
        }

        // The disk to be looked at, and room for the machine that does it.
        let root = PathBuf::from(&record.repo.host);
        let looks = self.looks_ahead(&definition, &alone, &root, false)?;

        // A peer target is in the host's memory budget and counts against
        // the two peer targets a workspace may have (MP2 contract item 5).
        // After the agent's BUSY check above, so that a target the agent
        // made answers that first, and before the one self-test slot is
        // taken.
        let mut room = None;
        if target.is_peer() {
            let roster = self.roster(&name)?;
            let new = roster
                .store(MAIN)
                .load()
                .ok()
                .flatten()
                .is_none_or(|existing| existing.made_by == MadeBy::Check);
            let taken = self.peer_room(&name, MAIN, target.memory_mb(), new, &roster)?;
            taken.becomes(&format!("{name}/{MAIN}"), Stage::Kept);
            room = Some(taken);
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
                let _held = (held, room);
                Ok(supervisor.run_check(
                    &env,
                    &owner,
                    &definition,
                    (&target_text, &target),
                    repeat,
                    (looks.as_ref(), &root),
                    &job,
                ))
            })?;
        place.named(&job);
        Ok(CheckRunStarted { job })
    }

    /// Ask the workspace about every file a self-test will need (design
    /// 0013 §3.3): each must be a readable regular file; a file to copy in
    /// no larger than a copy moves.
    fn probe_check_files(
        &self,
        name: &str,
        session: &str,
        mut files: Vec<String>,
        sources: &[&str],
        peer: bool,
    ) -> Result<(), ApiError> {
        files.sort();
        files.dedup();
        let probed = if peer {
            // A peer target has no workspace tool of its own to ask; the
            // check asks the workspace directly, with the same tool call an
            // emulated target's file check makes (MP2 contract item 4).
            let (_record, access) = self.ready_access(name)?;
            let mut probed = Vec::with_capacity(files.len());
            for some in asked_together(&files) {
                probed.extend(self.with_target(
                    Some(name),
                    Some(MAIN),
                    session,
                    KIND,
                    |_target, _| {
                        let driver = self.workspace_target_driver(name, MAIN, &access)?;
                        driver.probe(some).map_err(crate::target::service::common)
                    },
                )?);
            }
            probed
        } else {
            let mut probed = Vec::with_capacity(files.len());
            for some in asked_together(&files) {
                probed.extend(self.with_target(
                    Some(name),
                    Some(MAIN),
                    session,
                    KIND,
                    |target, _| {
                        target
                            .driver
                            .probe(some)
                            .map_err(crate::target::service::common)
                    },
                )?);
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
        Ok(())
    }

    /// The job behind `check.run`. `ahead` and `root` are for a check that
    /// wants the target's disk looked at.
    #[allow(clippy::too_many_arguments)]
    fn run_check(
        &self,
        name: &str,
        session: &str,
        definition: &CheckDefinition,
        (target_text, target): (&[u8], &TargetDefinition),
        repeat: u32,
        (ahead, root): (Option<&LooksAhead>, &Path),
        job: &HostJobContext,
    ) -> Judged {
        let looks = ahead.map(|ahead| ahead.begin(self, job));
        let site = WorkspaceSite {
            supervisor: self,
            name,
            session,
            target: MAIN.to_string(),
            audited: looks.as_ref().map(|looks| AtShared {
                looks,
                root,
                image: &target.image,
            }),
        };
        let bench = SiteBench::new(&site, target_text);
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
    /// Which of the workspace's targets: `main` for `check/v1`.
    target: String,
    /// Its disk as it was handed in, for a check that wants it looked at.
    audited: Option<AtShared<'a>>,
}

impl Site for WorkspaceSite<'_> {
    fn with<T>(
        &self,
        action: impl FnOnce(&Target<'_>, u64) -> Result<T, ApiError>,
    ) -> Result<T, ApiError> {
        self.supervisor.with_target(
            Some(self.name),
            Some(&self.target),
            self.session,
            KIND,
            |target, record| action(target, record.memory_mb),
        )
    }

    fn reach<T>(
        &self,
        reaching: Reaching<'_>,
        run: impl FnOnce(&Target<'_>, &Reach) -> Result<T, reach::Outcome>,
    ) -> Result<T, (ApiError, About)> {
        self.supervisor.reach_target_told(
            Some(self.name),
            Some(&self.target),
            self.session,
            KIND,
            reaching,
            run,
        )
    }

    fn recognizer(&self) -> Arc<dyn Recognizer> {
        self.supervisor.recognizer()
    }

    fn reading(&self) -> Arc<LastReading> {
        self.supervisor
            .reading_of(&format!("{}/{}", self.name, self.target))
    }

    fn store(&self) -> TargetStore {
        // The roster was opened (and an M2 target moved) by the calls before.
        Roster::new_unchecked(&self.supervisor.targets_root(), self.name).store(&self.target)
    }

    fn out_path(&self, dst: &str) -> Result<String, reach::Outcome> {
        // Back into the workspace's shared directory.
        reach::work_path("dst", dst)
    }

    fn start(
        &self,
        target: &Target<'_>,
        hosting_memory_mb: u64,
        text: &[u8],
        clocks: Vec<ClockChange>,
    ) -> Result<(), ApiError> {
        self.supervisor
            .start_for_check(self.name, target, hosting_memory_mb, text, clocks)
    }

    fn start_again(&self, target: &Target<'_>, hosting_memory_mb: u64) -> Result<(), ApiError> {
        self.supervisor
            .start_again_for_check(self.name, target, hosting_memory_mb)
    }

    fn look_at_disk(&self, step: &AuditStep, wanted: &dyn Fn() -> bool) -> Result<Look, ApiError> {
        match self.audited {
            Some(at) => at.look(step, wanted),
            None => Err(not_here("have a disk looked at")),
        }
    }
}

impl Supervisor {
    /// `check.run` of a `check/v2` definition (design 0013 §10.4): several
    /// targets, named networks, perhaps a matrix. Everything that keeps it
    /// from starting is answered here, as for `check/v1`.
    fn check_run_v2(
        self: &Arc<Self>,
        name: &str,
        record: &super::WorkspaceRecord,
        definition: CheckDefinition,
        params: &CheckRunParams,
        session: &str,
    ) -> Result<CheckRunStarted, ApiError> {
        let mut texts: BTreeMap<String, Vec<u8>> = BTreeMap::new();
        let mut targets: BTreeMap<String, TargetDefinition> = BTreeMap::new();
        for (target, path) in definition.target_paths() {
            if !sysemble_api::is_work_relative_path(&path) {
                return Err(ApiError::invalid(format!(
                    "targets.{target}: `{path}` must be a path under /work (not absolute, no `..`)"
                )));
            }
            let text = self.read_definition(&record.repo.host, &path)?;
            let parsed = self.definition_for_here(&text).map_err(|error| {
                ApiError::new(error.code, format!("targets.{target}: {}", error.message))
            })?;
            if parsed.is_workspace() {
                return Err(super::states::only_for_a_verdict());
            }
            if let Some(problem) = parsed.memory_problem(record.memory_mb) {
                return Err(ApiError::invalid(format!("targets.{target}: {problem}")));
            }
            texts.insert(target.clone(), text);
            targets.insert(target, parsed);
        }
        let problems = definition.problems_with(&targets);
        if !problems.is_empty() {
            return Err(ApiError::invalid(format!(
                "the check definition `{}` cannot be run: {}",
                params.file,
                problems.join("; ")
            )));
        }
        if targets.values().any(TargetDefinition::is_peer) {
            return Err(check_v2_peer_refusal(PeerGate::CheckRun));
        }
        let repeat = params.repeat.unwrap_or_else(|| definition.repeat());
        // Without a matrix there is one cell, and it must fit (contract N4);
        // with one, a cell that does not is recorded as such (N10).
        let limit = record
            .memory_mb
            .saturating_sub(sysemble_api::HOST_MEMORY_RESERVE_MB);
        let wanted: u64 = targets.values().map(TargetDefinition::memory_mb).sum();
        if definition.matrix.is_empty() && wanted > limit {
            return Err(ApiError::new(
                ErrorCode::SysembleBudgetExceeded,
                format!(
                    "the targets want {wanted} MiB together; workspace `{name}` gives targets {limit} MiB"
                ),
            )
            .with_next("give the targets less memory, or the workspace more"));
        }

        // Every file any target, any copy or any cell of the matrix needs.
        let sources: Vec<&str> = definition.referenced_files();
        let files: Vec<String> = targets
            .values()
            .flat_map(|target| target.referenced_files())
            .chain(sources.iter().copied())
            .chain(definition.matrix_images())
            .map(str::to_string)
            .collect();
        self.probe_check_files(name, session, files, &sources, false)?;

        // What is in the workspace already (contract N9): a target or a
        // network of the same name that is not a self-test's is not
        // replaced.
        let roster = self.roster(name)?;
        let unreadable = |error: std::io::Error| {
            ApiError::internal(format!(
                "what workspace `{name}` holds cannot be read: {error}"
            ))
        };
        for target in targets.keys() {
            if let Ok(Some(existing)) = roster.store(target).load() {
                if existing.made_by == MadeBy::Agent {
                    return Err(ApiError::new(
                        ErrorCode::SysembleBusy,
                        format!(
                            "workspace `{name}` has a target `{target}` that a self-test did not leave there"
                        ),
                    )
                    .with_next(format!(
                        "remove it first: sysemble target down {name} --name {target}"
                    )));
                }
            }
        }
        let book = roster.networks().map_err(unreadable)?;
        for net in definition.networks.keys() {
            let Some(entry) = book.get(net) else {
                continue;
            };
            let agents_on_it = roster
                .users_of(net)
                .map_err(unreadable)?
                .into_iter()
                .filter(|user| {
                    roster
                        .store(user)
                        .load()
                        .ok()
                        .flatten()
                        .is_none_or(|existing| existing.made_by == MadeBy::Agent)
                })
                .collect::<Vec<_>>();
            if entry.made_by == MadeBy::Agent || !agents_on_it.is_empty() {
                return Err(ApiError::new(
                    ErrorCode::SysembleBusy,
                    format!(
                        "workspace `{name}` has a network `{net}` that a self-test did not make, or that an agent's target is on"
                    ),
                )
                .with_next(format!("remove it first: sysemble net rm {name} {net}")));
            }
        }

        let root = PathBuf::from(&record.repo.host);
        let looks = self.looks_ahead(&definition, &targets, &root, false)?;

        let place = self
            .checks
            .take(name.to_string())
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
        let (env, owner) = (name.to_string(), session.to_string());
        let memory_mb = record.memory_mb;
        let held = place.guard();
        let job =
            self.jobs
                .spawn_host_judged(KIND, Some(name.to_string()), session, move |job| {
                    let _held = held;
                    Ok(supervisor.run_check_v2(
                        &env,
                        &owner,
                        &definition,
                        &Targets {
                            texts: &texts,
                            definitions: &targets,
                        },
                        memory_mb,
                        repeat,
                        (looks.as_ref(), &root),
                        &job,
                    ))
                })?;
        place.named(&job);
        Ok(CheckRunStarted { job })
    }

    /// The job behind a `check/v2` self-test: each cell of the matrix (one
    /// when there is none) executed `repeat` times in the workspace.
    #[allow(clippy::too_many_arguments)]
    fn run_check_v2(
        &self,
        name: &str,
        session: &str,
        definition: &CheckDefinition,
        targets: &Targets<'_>,
        memory_mb: u64,
        repeat: u32,
        (ahead, root): (Option<&LooksAhead>, &Path),
        job: &HostJobContext,
    ) -> Judged {
        let looks = ahead.map(|ahead| ahead.begin(self, job));
        let say = |line: &str| {
            let _ = job.progress(line);
        };
        let cells = definition.matrix_cells();
        let count = cells.len();
        let networks: Vec<(String, String)> = definition
            .networks
            .iter()
            .map(|(net, spec)| (net.clone(), spec.subnet.clone()))
            .collect();
        let first = Cell::new(true);
        let limit = memory_mb.saturating_sub(sysemble_api::HOST_MEMORY_RESERVE_MB);
        let mut results: Vec<(MatrixCellResult, CheckResult)> = Vec::new();
        for (index, settings) in cells.iter().enumerate() {
            let cell = index as u32 + 1;
            let begun = Instant::now();
            let not_started = |why: &str| MatrixCellResult {
                cell,
                settings: settings.clone(),
                verdict: Verdict::Inconclusive,
                reason: Some(Reason::NotRun),
                tally: Tally {
                    inconclusive: repeat,
                    ..Tally::default()
                },
                evidence: None,
                not_started: Some(why.to_string()),
                elapsed_ms: millis(begun),
                verdict_ms: 0,
            };
            if job.cancelled() {
                results.push((not_started("cancelled"), nothing_run()));
                continue;
            }
            let definitions = definitions_of_cell(targets.definitions, settings);
            let wanted: u64 = definitions.values().map(TargetDefinition::memory_mb).sum();
            if wanted > limit {
                say(&format!(
                    "cell {cell}/{count}: the targets want {wanted} MiB; the workspace gives targets {limit} MiB"
                ));
                results.push((not_started("budget"), nothing_run()));
                continue;
            }
            if count > 1 {
                say(&format!("cell {cell}/{count}: {}", settings_text(settings)));
            }
            let texts: BTreeMap<String, Vec<u8>> = definitions
                .iter()
                .map(|(target, definition)| {
                    let changed = settings.iter().any(|setting| &setting.target == target);
                    let text = if changed {
                        serde_json::to_vec(definition).unwrap_or_default()
                    } else {
                        targets.texts.get(target).cloned().unwrap_or_default()
                    };
                    (target.clone(), text)
                })
                .collect();
            let sites: BTreeMap<String, WorkspaceSite<'_>> = texts
                .keys()
                .map(|target| {
                    (
                        target.clone(),
                        WorkspaceSite {
                            supervisor: self,
                            name,
                            session,
                            target: target.clone(),
                            audited: looks.as_ref().map(|looks| AtShared {
                                looks,
                                root,
                                image: &definitions[target].image,
                            }),
                        },
                    )
                })
                .collect();
            let benches: BTreeMap<String, SiteBench<'_, WorkspaceSite<'_>>> = sites
                .iter()
                .map(|(target, site)| (target.clone(), SiteBench::new(site, &texts[target])))
                .collect();
            let rig = WorkspaceRig {
                supervisor: self,
                name,
                session,
                benches: &benches,
                networks: &networks,
                first: &first,
            };
            let clock = WallClock::new();
            let judging = Instant::now();
            let result = RigExecutor {
                rig: &rig,
                clock: &clock,
                cancelled: &|| job.cancelled(),
                progress: &say,
            }
            .run_all(definition, repeat, Protection::SelfTest);
            let verdict_ms = millis(judging);
            results.push((
                MatrixCellResult {
                    cell,
                    settings: settings.clone(),
                    verdict: result.verdict,
                    reason: result.reason,
                    tally: result.tally,
                    evidence: None,
                    not_started: None,
                    elapsed_ms: millis(begun),
                    verdict_ms,
                },
                result,
            ));
        }
        let stopped_on_request = job.cancelled()
            && results.iter().any(|(cell, result)| {
                cell.not_started.as_deref() == Some("cancelled")
                    || result.runs.iter().any(|run| {
                        run.steps.is_empty()
                            || run
                                .steps
                                .iter()
                                .any(|step| step.reason == Some(Reason::Cancelled))
                    })
            });
        let result = if definition.matrix.is_empty() {
            results
                .pop()
                .map(|(_, result)| result)
                .unwrap_or_else(nothing_run)
        } else {
            let cells: Vec<MatrixCellResult> =
                results.iter().map(|(cell, _)| cell.clone()).collect();
            let (verdict, reason) = matrix_verdict(&cells);
            let mut tally = Tally::default();
            for cell in &cells {
                tally.pass += cell.tally.pass;
                tally.fail += cell.tally.fail;
                tally.inconclusive += cell.tally.inconclusive;
            }
            CheckResult {
                protection: Protection::SelfTest,
                verdict,
                reason,
                tally,
                runs: Vec::new(),
                evidence: None,
                limitations: results
                    .iter()
                    .flat_map(|(cell, result)| {
                        result
                            .limitations
                            .iter()
                            .map(move |text| format!("cell {}: {text}", cell.cell))
                    })
                    .collect(),
                cells,
                baseline: None,
                check_confirmed: None,
            }
        };
        Judged {
            exit_code: exit_code_of(result.verdict),
            result: serde_json::to_value(&result).unwrap_or(serde_json::Value::Null),
            stopped_on_request,
        }
    }
}

/// The result of a cell, or a definition, none of whose executions began.
fn nothing_run() -> CheckResult {
    CheckResult {
        protection: Protection::SelfTest,
        verdict: Verdict::Inconclusive,
        reason: Some(Reason::NotRun),
        tally: Tally::default(),
        runs: Vec::new(),
        evidence: None,
        limitations: Vec::new(),
        cells: Vec::new(),
        baseline: None,
        check_confirmed: None,
    }
}

/// The target definitions of a `check/v2` self-test: as read, and parsed.
struct Targets<'a> {
    texts: &'a BTreeMap<String, Vec<u8>>,
    definitions: &'a BTreeMap<String, TargetDefinition>,
}

/// `memory_mb=512, server.image=out/b.img` — a cell's settings, for a person.
fn settings_text(settings: &[MatrixSetting]) -> String {
    settings
        .iter()
        .map(|setting| format!("{}.{}={}", setting.target, setting.field, setting.value))
        .collect::<Vec<_>>()
        .join(", ")
}

/// The targets of a `check/v2` self-test and the networks between them, in
/// one workspace (design 0013 §10.4).
struct WorkspaceRig<'a> {
    supervisor: &'a Supervisor,
    name: &'a str,
    session: &'a str,
    benches: &'a BTreeMap<String, SiteBench<'a, WorkspaceSite<'a>>>,
    /// The definition's networks: name and subnet.
    networks: &'a [(String, String)],
    /// Whether no execution of this job has begun yet: the first one also
    /// clears what an earlier self-test left under other names.
    first: &'a Cell<bool>,
}

impl Rig for WorkspaceRig<'_> {
    fn bench(&self, name: &str) -> Option<&dyn Bench> {
        self.benches.get(name).map(|bench| bench as &dyn Bench)
    }

    fn begin_run(&self, _run: u32) -> Result<(), ApiError> {
        for bench in self.benches.values() {
            bench.remove()?;
        }
        if self.first.get() {
            let roster = self.supervisor.roster(self.name)?;
            let records = roster.records().map_err(|error| {
                ApiError::internal(format!(
                    "the targets of workspace `{}` cannot be listed: {error}",
                    self.name
                ))
            })?;
            for (other, record) in records {
                let left_by_a_check = record.is_some_and(|record| record.made_by == MadeBy::Check);
                if left_by_a_check && !self.benches.contains_key(&other) {
                    self.supervisor.with_target(
                        Some(self.name),
                        Some(&other),
                        self.session,
                        KIND,
                        |target, _| target.down(false),
                    )?;
                }
            }
        }
        self.supervisor
            .networks_for_check(self.name, self.networks, self.first.get())?;
        self.first.set(false);
        Ok(())
    }

    fn probe(
        &self,
        net: &str,
        address: &str,
        port: u16,
        timeout: std::time::Duration,
    ) -> Result<Probe, ApiError> {
        self.supervisor
            .probe_in(self.name, net, address, port, timeout)
    }
}

/// Milliseconds since `since`, for the timings of matrix cells and bisection
/// steps (contract N10, N13, revision 4).
pub(super) fn millis(since: Instant) -> u64 {
    u64::try_from(since.elapsed().as_millis()).unwrap_or(u64::MAX)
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
