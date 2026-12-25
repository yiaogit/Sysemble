//! `env.suspend` and `target.suspend` (design 0028): a machine is kept with
//! its memory, goes on from it, or loses it; what is refused meanwhile; and
//! what the status methods say of it.
//!
//! The order of the locks is that of the window methods, with the slot taken
//! alone: the handover lock, then the workspace for this operation only.
//! Neither is waited for. While a helper writes the memory no table is held:
//! its machine has been taken out, and every other workspace is served.

use std::collections::BTreeMap;
use std::sync::TryLockError;
use std::time::{Duration, Instant};

use serde_json::json;
use sysemble_api::{
    Actor, ApiError, EnvSuspendParams, EnvSuspendResult, ErrorCode, SuspendAction, SuspendStatus,
    TargetState, TargetSuspendParams, TargetSuspendResult, DEFAULT_TARGET_NAME,
};

use super::forwards::ForwardEnd;
use super::helper::Helper;
use super::save::{keep, NotSaved, SaveSupport, SCREEN_LOCKED};
use super::suspended::{Belongs, Place, SavedRecord};
use super::window::{CloseReason, WindowKey};
use super::{record, user_controls, write_record, HelperSpec, Supervisor, WorkspaceRecord};
use crate::i18n::{fill, tr};
use crate::oplog::{params_sha256, OplogEntry};
use crate::target::peer::devices::OutboundGrant;
use crate::target::peer::PeerDriver;
use crate::target::roster::{NetworkBook, Roster};
use crate::target::store::TargetRecord;

/// What the host's disk must have left once the memory is on it.
const MARGIN_BYTES: u64 = 1 << 30;
const MIB: u64 = 1 << 20;

/// Why the runtime itself drops a kept memory, for the history.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Dropped {
    Stop,
    Remove,
    Restore,
    Reset,
}

/// What a peer target that is suspended may still be asked: what is answered
/// from what is kept, and to go away.
const WITHOUT_THE_MACHINE: [&str; 4] = [
    "target.status",
    "target.list",
    "target.serial",
    "target.down",
];

impl Supervisor {
    /// `env.suspend`. Who may ask and the shape of the parameters are
    /// decided before this is reached.
    pub fn env_suspend(&self, params: &EnvSuspendParams) -> Result<EnvSuspendResult, ApiError> {
        let started = Instant::now();
        let name = self.resolve_existing(Some(&params.env), "")?;
        self.refuse_archived(&name)?;
        if self
            .record(&name)
            .is_some_and(|record| record.display.is_none())
        {
            return Err(no_display());
        }
        let action = params.action;
        let act = || match action {
            SuspendAction::Suspend => self.suspend_workspace(&name).map(Some),
            SuspendAction::Resume => self.resume_workspace(&name).map(|()| None),
            SuspendAction::Discard => {
                self.workspace_place(&name).discard().map_err(not_dropped)?;
                // What ran in it has stopped with it.
                self.stop_targets(&name);
                Ok(None)
            }
        };
        let state = || {
            (
                self.workspace_place(&name).load(),
                self.record(&name)
                    .is_some_and(|record| record.state == "ready"),
            )
        };
        self.changing_suspension(&name, "env.suspend", action, started, state, act)
    }

    /// `target.suspend`; see [`env_suspend`](Self::env_suspend).
    pub fn target_suspend(
        &self,
        params: &TargetSuspendParams,
    ) -> Result<TargetSuspendResult, ApiError> {
        let started = Instant::now();
        let name = self.resolve_existing(Some(&params.env), "")?;
        self.refuse_archived(&name)?;
        let which = self
            .roster(&name)?
            .resolve(params.name.as_deref())?
            .unwrap_or_else(|| DEFAULT_TARGET_NAME.to_string());
        self.peer_to_suspend(&name, &which)?;
        let action = params.action;
        let act = || {
            // Another call may have replaced it before the locks were had.
            let record = self.peer_to_suspend(&name, &which)?;
            let driver = self.peer_driver(&name, &which, None);
            match action {
                SuspendAction::Suspend => {
                    self.suspend_peer(&name, &which, &record, &driver).map(Some)
                }
                SuspendAction::Resume => {
                    // Only the user gets here, and only from the app.
                    let driver =
                        driver.as_it_was(&record.instance, OutboundGrant::asked_by_the_user());
                    self.resume_peer(&name, &which, &record, &driver)
                        .map(|()| None)
                }
                SuspendAction::Discard => {
                    driver.saved_place().discard().map_err(not_dropped)?;
                    Ok(None)
                }
            }
        };
        let state = || {
            let driver = self.peer_driver(&name, &which, None);
            let running = self
                .peer_to_suspend(&name, &which)
                .is_ok_and(|record| driver.is_running(&record.instance));
            (driver.saved_place().load(), running)
        };
        self.changing_suspension(&name, "target.suspend", action, started, state, act)
    }

    /// The part both methods share: who is in control, what needs no change,
    /// the locks, and the answer. `state` says whether the machine is
    /// suspended and whether it runs; `act` does it and gives the record of
    /// a machine that is suspended now.
    fn changing_suspension(
        &self,
        name: &str,
        kind: &str,
        action: SuspendAction,
        started: Instant,
        state: impl Fn() -> (Option<SavedRecord>, bool),
        act: impl FnOnce() -> Result<Option<SavedRecord>, ApiError>,
    ) -> Result<EnvSuspendResult, ApiError> {
        // `Some`: the machine is already as asked, and what it is.
        let settled = || -> Result<Option<Option<SavedRecord>>, ApiError> {
            if !user_controls(self.paths(name).read_ownership().owner()) {
                return Err(user_not_in_control());
            }
            match (action, state()) {
                (SuspendAction::Suspend, (Some(saved), _)) => Ok(Some(Some(saved))),
                (SuspendAction::Resume, (None, true)) | (SuspendAction::Discard, (None, _)) => {
                    Ok(Some(None))
                }
                (SuspendAction::Resume, (None, false)) => Err(nothing_kept()),
                _ => Ok(None),
            }
        };
        let answer = |saved: Option<SavedRecord>, warnings: Vec<String>| EnvSuspendResult {
            suspended: saved.is_some(),
            since: saved.as_ref().map(|saved| saved.since.clone()),
            bytes: saved.as_ref().map(|saved| saved.memory_bytes),
            ms: started.elapsed().as_millis() as u64,
            warnings,
        };
        if let Some(saved) = settled()? {
            return Ok(answer(saved, Vec::new()));
        }
        // Asked of the guest, so before the workspace is taken.
        if action == SuspendAction::Suspend {
            self.look_at_jobs(name);
        }
        let lock = self.handover_lock(name);
        let _handover = match lock.try_lock() {
            Ok(guard) => guard,
            Err(TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
            Err(TryLockError::WouldBlock) => return Err(workspace_changing()),
        };
        let _alone = self
            .try_exclusive(name, kind)
            .map_err(|_| workspace_changing())?;
        if let Some(saved) = settled()? {
            return Ok(answer(saved, Vec::new()));
        }
        let mut warnings = Vec::new();
        if action == SuspendAction::Suspend {
            self.refuse_with_jobs(name)?;
            if kind == "env.suspend" && self.channels.sockets(name) != (None, None) {
                warnings.push(tr("附上的凭证已经取下，继续之后要用就重新附上").to_string());
            }
        }
        Ok(answer(act()?, warnings))
    }

    // ---- The workspace.

    fn workspace_place(&self, name: &str) -> Place {
        Place::workspace(&self.paths(name).dir)
    }

    fn suspend_workspace(&self, name: &str) -> Result<SavedRecord, ApiError> {
        self.observe_helper(name)?;
        let mut record = self
            .record(name)
            .filter(|record| record.state == "ready")
            .ok_or_else(machine_not_running)?;
        let running = self.running_peers(name)?;
        if !running.is_empty() {
            return Err(peers_running(&running));
        }
        let support = self.workspace_support(name).ok_or_else(helper_gone)?;
        let place = self.workspace_place(name);
        self.can_be_kept(&support, &place, record.memory_mb)?;
        self.close_windows(name, CloseReason::Suspend)?;
        self.close_forwards(name, None, ForwardEnd::Suspend);
        // Before the memory is written, as before any stop.
        self.credentials_off(name);
        self.machine_gone(name);
        let access = self.access(&record);
        crate::exec::ssh::remove_control_socket(&access);

        // From here the state keeps everybody from asking the helper, which
        // is no longer in the table.
        self.write_state(&mut record, "stopping")?;
        let helper = self
            .helpers
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(name);
        let Some(mut helper) = helper else {
            self.write_state(&mut record, "ready")?;
            return Err(helper_gone());
        };
        let kept = keep(
            &place,
            Belongs::here(&self.config.helper_program, configuration(&record)),
            self.config.suspend_timeout,
            &mut |question, timeout| {
                helper
                    .ask_raw(question, timeout)
                    .map_err(|error| error.to_string())
            },
        );
        match kept {
            Ok(saved) => {
                // After a save this cuts the power: the guest writes nothing
                // more (design 0028 §5).
                helper.stop(self.config.helper_shutdown_timeout);
                drop(helper);
                self.windows.reset(&WindowKey::workspace(name));
                record.helper = None;
                self.write_state(&mut record, "stopped")?;
                Ok(saved)
            }
            Err(error) => {
                // The handle and the state become visible together, as when a
                // workspace starts.
                let mut helpers = self.helpers.lock().unwrap_or_else(|p| p.into_inner());
                helpers.insert(name.to_string(), helper);
                let written = self.write_state(&mut record, "ready");
                drop(helpers);
                written?;
                if !error.silent {
                    let _ = self.connect_with_retry(&access, None);
                    let _ = self.config.executor.sync_clock(&access);
                }
                Err(not_kept(error))
            }
        }
    }

    fn resume_workspace(&self, name: &str) -> Result<(), ApiError> {
        let mut record = self.record(name).ok_or_else(nothing_kept)?;
        let place = self.workspace_place(name);
        let saved = place.load().ok_or_else(nothing_kept)?;
        let now = Belongs::here(&self.config.helper_program, configuration(&record));
        refuse_elsewhere(&saved.belongs.changed(&now))?;
        let _room = self.room_for_workspace(name, record.memory_mb)?;
        place.put_disk_in_place().map_err(not_usable)?;
        record.warnings.clear();
        self.write_state(&mut record, "starting")?;
        let started = self.start_from_memory(&record, &place);
        let helper = match started {
            Ok(helper) => helper,
            Err(error) => {
                record.helper = None;
                self.write_state(&mut record, "stopped")?;
                return Err(error);
            }
        };
        record.helper = Some(record::HelperIdentity {
            pid: helper.pid,
            boot_id: helper.boot_id.clone(),
            started_at: helper.started_at.clone(),
        });
        self.credentials_off(name);
        let mut helpers = self.helpers.lock().unwrap_or_else(|p| p.into_inner());
        helpers.insert(name.to_string(), helper);
        self.write_state(&mut record, "ready")
    }

    /// A helper whose machine has gone on from the memory in `place`, can be
    /// logged in to, and has used the memory up. On an error nothing runs
    /// and the workspace is suspended as before.
    fn start_from_memory(
        &self,
        record: &WorkspaceRecord,
        place: &Place,
    ) -> Result<Helper, ApiError> {
        let name = &record.name;
        let paths = self.paths(name);
        let spec = self.spec_from_record(record, false)?;
        let mut helper = Helper::launch_from(
            &HelperSpec {
                program: self.config.helper_program.clone(),
                image_dir: spec.image_dir.clone(),
                state_dir: paths.dir.clone(),
                control_dir: paths.control(),
                name: name.clone(),
                cpus: spec.cpus,
                memory_mb: spec.memory_mb,
                mac: record.mac.clone(),
                repo: spec.repo.clone(),
                repo_ro: spec.repo_mode == sysemble_api::RepoMode::Ro,
                mode: None,
                extra_disk: None,
                egress_off: spec.network == sysemble_api::NetworkMode::Off,
                shutdown_timeout: self.config.helper_shutdown_timeout,
                log_path: paths.helper_log(),
                display: spec.display.map(|display| (display.width, display.height)),
                sound: record.sound,
                window: spec.display.map(|display| super::window::WindowSeat {
                    ledger: std::sync::Arc::clone(&self.windows),
                    key: WindowKey::workspace(name),
                    baseline: (display.width, display.height),
                }),
            },
            Some(&place.memory()),
        )
        .map_err(|error| not_restored(&error.to_string()))?;
        let access = self.access(record);
        let reached = (|| {
            let ready = helper
                .wait_ready(self.config.ready_timeout.max(self.config.suspend_timeout))
                .map_err(|error| not_restored(&error.to_string()))?;
            let address = record.address.as_deref().unwrap_or_default();
            if ready.guest_ip != address {
                return Err(not_restored(&format!(
                    "the helper says the guest's address is `{}`, not {address}",
                    ready.guest_ip
                )));
            }
            self.connect_with_retry(&access, None).map_err(|error| {
                ApiError::new(
                    error.code,
                    fill(
                        "机器从存下的内存继续了，但登录不上：{why}",
                        &[("why", &error.message)],
                    ),
                )
                .with_next(tr(TRY_OR_DISCARD))
            })?;
            let _ = self.config.executor.sync_clock(&access);
            place.used().map_err(not_usable)
        })();
        if let Err(error) = reached {
            helper.stop(self.config.helper_shutdown_timeout);
            crate::exec::ssh::remove_control_socket(&access);
            self.windows.reset(&WindowKey::workspace(name));
            return Err(error);
        }
        Ok(helper)
    }

    fn write_state(&self, record: &mut WorkspaceRecord, state: &str) -> Result<(), ApiError> {
        record.state = state.to_string();
        write_record(&self.paths(&record.name), record)
            .map_err(|error| ApiError::internal(format!("cannot write workspace.json: {error}")))?;
        self.records().insert(record.name.clone(), record.clone());
        Ok(())
    }

    fn workspace_support(&self, name: &str) -> Option<SaveSupport> {
        self.helpers
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(name)
            .map(|helper| helper.save_support.clone())
    }

    // ---- A peer target.

    fn peer_to_suspend(&self, name: &str, which: &str) -> Result<TargetRecord, ApiError> {
        let record = self
            .roster(name)?
            .store(which)
            .load()
            .map_err(|error| {
                ApiError::internal(format!(
                    "the record of target `{which}` in workspace `{name}` cannot be read: {error}"
                ))
            })?
            .ok_or_else(|| {
                ApiError::new(
                    ErrorCode::SysembleNotFound,
                    fill(
                        "工位 `{env}` 里没有被测机 `{name}`",
                        &[("env", &name), ("name", &which)],
                    ),
                )
                .with_next(fill(
                    "先看有哪些被测机：sysemble target list {env}",
                    &[("env", &name)],
                ))
            })?;
        if record.is_peer() {
            Ok(record)
        } else {
            Err(not_a_peer_target())
        }
    }

    fn suspend_peer(
        &self,
        name: &str,
        which: &str,
        record: &TargetRecord,
        driver: &PeerDriver,
    ) -> Result<SavedRecord, ApiError> {
        let support = driver
            .save_support(&record.instance)
            .ok_or_else(machine_not_running)?;
        self.can_be_kept(&support, &driver.saved_place(), record.memory_mb)?;
        let key = WindowKey::target(name, which);
        self.close_window_of(&key, CloseReason::Suspend)?;
        self.close_forwards(name, Some(which), ForwardEnd::Suspend);
        let saved = driver
            .suspend(
                &record.instance,
                self.peer_belongs(driver, record),
                self.config.suspend_timeout,
            )
            .map_err(not_kept)?;
        self.windows.reset(&key);
        self.note_target_state(name, which, TargetState::Stopped);
        Ok(saved)
    }

    fn resume_peer(
        &self,
        name: &str,
        which: &str,
        record: &TargetRecord,
        driver: &PeerDriver,
    ) -> Result<(), ApiError> {
        if self
            .record(name)
            .is_none_or(|record| record.state != "ready")
        {
            return Err(refused(
                ErrorCode::SysembleBusy,
                "被测机所在的工位没在运行",
                "先启动或继续工位，等它就绪后再继续被测机",
            ));
        }
        let saved = driver.saved_place().load().ok_or_else(nothing_kept)?;
        refuse_elsewhere(&saved.belongs.changed(&self.peer_belongs(driver, record)))?;
        let roster = self.roster(name)?;
        let _room = self.peer_room(name, which, record.memory_mb, false, &roster)?;
        driver
            .resume_saved(&record.instance)
            .map_err(|error| not_restored(&error.message))?;
        self.note_target_state(name, which, TargetState::Running);
        Ok(())
    }

    fn peer_belongs(&self, driver: &PeerDriver, record: &TargetRecord) -> Belongs {
        let machine = driver
            .configuration(&record.instance)
            .unwrap_or_default()
            .into_iter()
            .map(|(name, value)| (name.to_string(), value))
            .collect();
        Belongs::here(&self.config.helper_program, machine)
    }

    fn note_target_state(&self, name: &str, which: &str, state: TargetState) {
        if let Ok(roster) = self.roster(name) {
            let store = roster.store(which);
            if let Ok(Some(mut record)) = store.load() {
                record.state = state;
                let _ = store.save(&record);
            }
        }
    }

    /// The peer targets of workspace `name` that run, by name.
    fn running_peers(&self, name: &str) -> Result<Vec<String>, ApiError> {
        Ok(self
            .peers_of(name)
            .into_iter()
            .filter(|(which, record)| {
                self.peer_driver(name, which, None)
                    .is_running(&record.instance)
            })
            .map(|(which, _)| which)
            .collect())
    }

    fn peers_of(&self, name: &str) -> Vec<(String, TargetRecord)> {
        Roster::open(&self.targets_root(), name)
            .and_then(|roster| roster.records())
            .unwrap_or_default()
            .into_iter()
            .filter_map(|(which, record)| Some((which, record.filter(|r| r.is_peer())?)))
            .collect()
    }

    /// The peer targets of workspace `name` that are suspended, by name.
    fn suspended_peers(&self, name: &str) -> Vec<String> {
        self.peers_of(name)
            .into_iter()
            .map(|(which, _)| which)
            .filter(|which| self.peer_suspended(name, which))
            .collect()
    }

    /// Whether peer target `which` of workspace `name` is suspended.
    pub(super) fn peer_suspended(&self, name: &str, which: &str) -> bool {
        self.peer_driver(name, which, None)
            .saved_place()
            .load()
            .is_some()
    }

    // ---- What both ask first.

    fn can_be_kept(
        &self,
        support: &SaveSupport,
        place: &Place,
        memory_mb: u64,
    ) -> Result<(), ApiError> {
        if let Some(why) = support.why_not() {
            return Err(ApiError::new(ErrorCode::SysembleHostUnsupported, why)
                .with_next(tr("用停机代替：没存盘的东西先在机器里存好")));
        }
        // On macOS the disk is cloned and takes no room; elsewhere it is
        // copied.
        let disk = if cfg!(target_os = "macos") {
            0
        } else {
            place.disk_bytes()
        };
        let needed = memory_mb * MIB + MARGIN_BYTES + disk;
        let free = self
            .config
            .suspend_free_bytes
            .or_else(|| crate::artifacts::free_bytes(&self.config.home));
        if let Some(free) = free.filter(|free| *free < needed) {
            return Err(ApiError::new(
                ErrorCode::SysembleBudgetExceeded,
                fill(
                    "宿主的盘放不下这台机器的内存：需要 {needed} MB，还有 {free} MB",
                    &[("needed", &needed.div_ceil(MIB)), ("free", &(free / MIB))],
                ),
            )
            .with_next(tr("先在宿主上腾出空间，再挂起"))
            .with_details(json!({"needed_bytes": needed, "free_bytes": free})));
        }
        Ok(())
    }

    /// Bring the records of the jobs in the guest up to date: one that has
    /// ended is not to stand in the way.
    fn look_at_jobs(&self, name: &str) {
        for job in self.jobs.unfinished_in(name) {
            if self.jobs.is_guest(&job) {
                let _ = self.jobs.status(&job, self);
            }
        }
    }

    fn refuse_with_jobs(&self, name: &str) -> Result<(), ApiError> {
        let jobs = self.jobs.unfinished_in(name);
        if jobs.is_empty() {
            return Ok(());
        }
        Err(refused(
            ErrorCode::SysembleBusy,
            "这台工位还有任务没结束",
            "等任务结束，或者先取消它们，再挂起",
        )
        .with_details(json!({"jobs": jobs})))
    }

    // ---- What is refused while a machine is suspended.

    /// Refuse what needs workspace `name` running, or would take its disk
    /// past its memory.
    pub(crate) fn refuse_while_suspended(&self, name: &str) -> Result<(), ApiError> {
        if self.workspace_place(name).load().is_none() {
            return Ok(());
        }
        Err(ApiError::new(
            ErrorCode::SysembleBusy,
            fill(
                "工位 `{name}` 挂起着：它的内存存在文件里，没有在运行",
                &[("name", &name)],
            ),
        )
        .with_next(tr("由用户在 App 里继续它，或者丢弃挂起的内存")))
    }

    /// Refuse `method` on a peer target that is suspended, unless it is
    /// answered without the machine.
    pub(super) fn refuse_on_suspended_target(
        &self,
        name: &str,
        which: &str,
        method: &str,
    ) -> Result<(), ApiError> {
        if WITHOUT_THE_MACHINE.contains(&method)
            || !self.is_peer_target(name, which)
            || !self.peer_suspended(name, which)
        {
            return Ok(());
        }
        Err(target_suspended(which))
    }

    /// Refuse a handback while the workspace or one of its peer targets is
    /// suspended: a handback keeps the disk of a workspace that can be
    /// frozen, and gives the agent machines it can use (design 0028 §4.6).
    pub(super) fn refuse_handback_while_suspended(&self, name: &str) -> Result<(), ApiError> {
        let suspended = self.refuse_while_suspended(name).err().or_else(|| {
            self.suspended_peers(name)
                .first()
                .map(|which| target_suspended(which))
        });
        match suspended {
            None => Ok(()),
            Some(error) => Err(error.with_next(tr("先继续或丢弃挂起的内存，再交还"))),
        }
    }

    // ---- Dropped with something else.

    /// Workspace `name` is being stopped, removed or given another disk (or,
    /// with `target`, that peer target stopped): the memory kept of it and
    /// of its peer targets goes, and each has the disk it had when it was
    /// suspended.
    pub(super) fn drop_kept_memory(
        &self,
        name: &str,
        target: Option<&str>,
        why: Dropped,
    ) -> Result<(), ApiError> {
        let mut places: Vec<(Option<String>, Place)> = Vec::new();
        if target.is_none() {
            places.push((None, self.workspace_place(name)));
        }
        for (which, _) in self.peers_of(name) {
            if target.is_none_or(|target| target == which) {
                let place = self.peer_driver(name, &which, None).saved_place();
                places.push((Some(which), place));
            }
        }
        for (which, place) in places {
            if place.load().is_none() {
                continue;
            }
            place.discard().map_err(not_dropped)?;
            self.note_dropped(
                name,
                which.as_deref(),
                match why {
                    Dropped::Stop => "挂起的内存丢弃了（停机）",
                    Dropped::Remove => "挂起的内存丢弃了（删除）",
                    Dropped::Restore => "挂起的内存丢弃了（恢复）",
                    Dropped::Reset => "挂起的内存丢弃了（重置）",
                },
            );
        }
        Ok(())
    }

    /// A row of the runtime's own in the history, like those of the windows
    /// it closes.
    fn note_dropped(&self, name: &str, target: Option<&str>, sentence: &str) {
        let sentence = tr(sentence);
        let (method, summary) = match target {
            None => ("env.suspend", sentence.to_string()),
            Some(target) => ("target.suspend", format!("{target}: {sentence}")),
        };
        let entry = OplogEntry {
            session: "system".to_string(),
            actor: Actor::System,
            method: method.to_string(),
            target: name.to_string(),
            params_sha256: params_sha256(&json!({"cause": "system"})),
            summary,
            result: "ok".to_string(),
            duration_ms: 0,
            job: None,
        };
        let written = self
            .oplog()
            .map_err(|error| error.message)
            .and_then(|oplog| oplog.append(entry).map_err(|error| error.to_string()));
        if let Err(error) = written {
            eprintln!(
                "sysemble-runtime: a dropped memory was not written to the operation log: {error}"
            );
        }
    }

    // ---- The runtime starts again.

    /// Look at what is kept of workspace `name` and its peer targets: a
    /// suspended machine stays suspended, what a suspend cut short has left
    /// is removed.
    pub(super) fn recover_suspended(&self, name: &str) {
        const CUT_SHORT: &str = "上一次挂起没有做完，存到一半的内存删掉了";
        if self.workspace_place(name).sweep() {
            self.note_dropped(name, None, CUT_SHORT);
        }
        for (which, _) in self.peers_of(name) {
            if self.peer_driver(name, &which, None).saved_place().sweep() {
                self.note_dropped(name, Some(&which), CUT_SHORT);
            }
        }
    }

    /// `forget_target` for a runtime that starts again. A peer target that
    /// is suspended stays: its disk lies on the host and was not being
    /// replaced with the workspace's. In a suspended workspace everything
    /// stays: its disk is the one that was kept with its memory, and what
    /// ran in it goes on with it.
    pub(super) fn forget_targets_not_suspended(&self, name: &str) {
        if self.workspace_place(name).load().is_some() {
            return;
        }
        let kept = self.suspended_peers(name);
        if kept.is_empty() {
            return self.forget_target(name);
        }
        let Ok(roster) = self.roster(name) else {
            return;
        };
        for which in roster.names().unwrap_or_default() {
            if !kept.contains(&which) {
                let _ = roster.store(&which).remove();
            }
        }
        let _ = roster.save_networks(&NetworkBook::default());
        self.machine_gone(name);
    }

    // ---- Status.

    /// Whether workspace `name` is suspended.
    pub(super) fn is_suspended(&self, name: &str) -> bool {
        self.workspace_place(name).load().is_some()
    }

    /// `env.status.suspend`.
    pub(super) fn suspend_status(&self, record: &WorkspaceRecord) -> SuspendStatus {
        if let Some(saved) = self.workspace_place(&record.name).load() {
            let now = Belongs::here(&self.config.helper_program, configuration(record));
            return suspended_status(&saved, &now);
        }
        if record.display.is_none() {
            return SuspendStatus {
                supported: Some(false),
                reason: Some(no_display().message),
                ..SuspendStatus::default()
            };
        }
        let support = (record.state == "ready")
            .then(|| self.workspace_support(&record.name))
            .flatten();
        running_status(support)
    }

    /// `target.status.suspend`, for a peer target.
    pub(super) fn target_suspend_status(&self, name: &str, which: &str) -> Option<SuspendStatus> {
        let record = self.peer_to_suspend(name, which).ok()?;
        let driver = self.peer_driver(name, which, None);
        Some(match driver.saved_place().load() {
            Some(saved) => suspended_status(&saved, &self.peer_belongs(&driver, &record)),
            None => running_status(driver.save_support(&record.instance)),
        })
    }
}

fn suspended_status(saved: &SavedRecord, now: &Belongs) -> SuspendStatus {
    let changed = saved.belongs.changed(now);
    SuspendStatus {
        suspended: true,
        since: Some(saved.since.clone()),
        bytes: Some(saved.memory_bytes),
        supported: Some(true),
        resumable: Some(changed.is_empty()),
        reason: (!changed.is_empty()).then(|| changed_message(&changed)),
    }
}

/// `None`: the machine does not run.
fn running_status(support: Option<SaveSupport>) -> SuspendStatus {
    SuspendStatus {
        supported: support.as_ref().map(|support| *support == SaveSupport::Yes),
        reason: match &support {
            Some(support) => support.why_not(),
            None => Some(tr("机器没在运行；能不能挂起，运行时才知道").to_string()),
        },
        ..SuspendStatus::default()
    }
}

/// The parts of a workspace's configuration its memory depends on.
fn configuration(record: &WorkspaceRecord) -> BTreeMap<String, String> {
    [
        ("cpus", record.cpus.to_string()),
        ("memory_mb", record.memory_mb.to_string()),
        ("mac", record.mac.clone()),
        ("address", record.address.clone().unwrap_or_default()),
        (
            "display",
            record.display.map_or("none".to_string(), |display| {
                format!("{}x{}", display.width, display.height)
            }),
        ),
        ("repo", format!("{} {}", record.repo.mode, record.repo.host)),
        ("sound", record.sound.to_string()),
        ("network", record.network.clone()),
        (
            "image",
            format!("{} {}", record.image.dir, record.image.disk_sha256),
        ),
    ]
    .into_iter()
    .map(|(name, value)| (name.to_string(), value))
    .collect()
}

const TRY_OR_DISCARD: &str = "可以再试一次；一直不行就丢弃挂起的内存，磁盘是挂起那一刻的样子";

fn refused(code: ErrorCode, message: &str, next: &str) -> ApiError {
    ApiError::new(code, tr(message)).with_next(tr(next))
}

fn no_display() -> ApiError {
    refused(
        ErrorCode::SysembleInvalidArgument,
        "这台工位没有显示器",
        "用带 display 的定义重新起",
    )
}

fn not_a_peer_target() -> ApiError {
    refused(
        ErrorCode::SysembleInvalidArgument,
        "模拟的被测机不能这样挂起",
        "用 target checkpoint 存一个保存点",
    )
    .with_details(json!({
        "backend": "emulated",
        "method": "target.suspend",
        "available": "never",
        "package": null,
    }))
}

fn user_not_in_control() -> ApiError {
    refused(
        ErrorCode::SysembleInvalidArgument,
        "控制权不在用户手里，不能挂起或继续",
        "先接管",
    )
}

fn workspace_changing() -> ApiError {
    refused(
        ErrorCode::SysembleBusy,
        "工位正忙：有命令在执行，或者正在交接、做检查点、恢复、停机或挂起",
        "等这个操作结束后再试",
    )
}

fn machine_not_running() -> ApiError {
    refused(
        ErrorCode::SysembleBusy,
        "机器没在运行，没有内存可以存",
        "先启动它，等它就绪后再试",
    )
}

fn helper_gone() -> ApiError {
    refused(
        ErrorCode::SysembleBusy,
        "这台机器的辅助进程不在，或机器刚停",
        "看过机器现在的状态、确认在运行后再试",
    )
}

fn nothing_kept() -> ApiError {
    refused(
        ErrorCode::SysembleInvalidArgument,
        "这台机器没有挂起，没有可以继续的内存",
        "照平常的办法启动它",
    )
}

fn peers_running(names: &[String]) -> ApiError {
    ApiError::new(
        ErrorCode::SysembleBusy,
        fill(
            "名下的平级被测机还在运行：{names}",
            &[("names", &names.join(", "))],
        ),
    )
    .with_next(tr("先挂起或停掉它们，再挂起工位"))
    .with_details(json!({"targets": names}))
}

fn target_suspended(which: &str) -> ApiError {
    ApiError::new(
        ErrorCode::SysembleBusy,
        fill(
            "被测机 `{name}` 挂起着：它的内存存在文件里，没有在运行",
            &[("name", &which)],
        ),
    )
    .with_next(tr("由用户在 App 里继续它，或者丢弃挂起的内存"))
}

fn changed_message(changed: &[String]) -> String {
    let names: Vec<&str> = changed
        .iter()
        .map(|name| match name.as_str() {
            "host" => tr("宿主"),
            "system" => tr("宿主的系统版本"),
            "helper" => tr("辅助进程"),
            other => other,
        })
        .collect();
    fill(
        "存下的内存不能在这里继续，与挂起时不同的是：{what}",
        &[("what", &names.join(", "))],
    )
}

fn refuse_elsewhere(changed: &[String]) -> Result<(), ApiError> {
    if changed.is_empty() {
        return Ok(());
    }
    Err(
        ApiError::new(ErrorCode::SysembleHostUnsupported, changed_message(changed))
            .with_next(tr(
                "换回挂起时的样子再继续，或者丢弃挂起的内存，磁盘是挂起那一刻的样子",
            ))
            .with_details(json!({"changed": changed})),
    )
}

fn not_kept(error: NotSaved) -> ApiError {
    if error.why.contains(SCREEN_LOCKED) {
        return screen_locked();
    }
    if error.silent {
        return ApiError::new(
            ErrorCode::SysembleBusy,
            fill(
                "辅助进程没有答复，内存没有存下：{why}",
                &[("why", &error.why)],
            ),
        )
        .with_next(tr(
            "看机器现在的状态，在运行就再试；辅助进程一直不回答时停机",
        ));
    }
    ApiError::new(
        ErrorCode::SysembleInternal,
        fill("内存没有存下，机器照常运行：{why}", &[("why", &error.why)]),
    )
    .with_next(tr("看宿主的盘还有没有空间，再试一次"))
}

/// The screen is locked: nothing is wrong with the machine or its memory.
fn screen_locked() -> ApiError {
    refused(
        ErrorCode::SysembleBusy,
        "这台 Mac 的屏幕锁着：保存内存、从内存继续都要用一把只在解锁时才给的钥匙",
        "解锁屏幕后再试",
    )
}

fn not_restored(why: &str) -> ApiError {
    if why.contains(SCREEN_LOCKED) {
        return screen_locked();
    }
    ApiError::new(
        ErrorCode::SysembleInternal,
        fill("从存下的内存继续失败，仍然挂起着：{why}", &[("why", &why)]),
    )
    .with_next(tr(TRY_OR_DISCARD))
}

fn not_usable(error: std::io::Error) -> ApiError {
    not_restored(&error.to_string())
}

fn not_dropped(error: std::io::Error) -> ApiError {
    ApiError::internal(fill("挂起的内存没能丢弃：{why}", &[("why", &error)]))
}

/// How long the helper may take to write the memory of a machine, or to
/// read it again.
pub(super) const SUSPEND_TIMEOUT: Duration = Duration::from_secs(300);
