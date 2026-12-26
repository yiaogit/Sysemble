//! Peer targets as the supervisor sees them (MP contract items 5, 6, 8):
//! which driver a target gets, what a peer target may not be asked, the room
//! it takes in the host's budget, and that none outlives its workspace or
//! the runtime.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, MutexGuard};

use sysemble_api::{
    ApiError, AssertKind, CheckDefinition, CheckStep, ErrorCode, PeerNetworkMode, TargetDefinition,
};

use super::forwards::ForwardEnd;
use super::window::WindowKey;
use super::Supervisor;
use crate::home::HomeLayout;
use crate::i18n::tr;
use crate::target::peer::room::{Occupant, Room, Stage};
use crate::target::peer::{self, checker, reader, PeerDriver};
use crate::target::roster::Roster;
use crate::target::service::parse_definition;
use crate::target::store::TargetStore;
use crate::target::{StopReason, TargetDriver};

/// At most this many peer targets per workspace (S33-M tried two).
pub(super) const PEERS_PER_WORKSPACE: usize = 2;

/// The sentence a memory refusal of a peer target adds (MP contract item 6).
const OTHER_MACHINES: &str = "virtual machines of other programs on this host take memory too, and this budget does not see them";

/// Which gate a peer-target refusal of the MP2 table answers (MP2 contract
/// items 1 and 2).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum PeerGate {
    CheckRun,
    VerifyRun,
}

impl PeerGate {
    pub(super) fn method(self) -> &'static str {
        match self {
            PeerGate::CheckRun => "check.run",
            PeerGate::VerifyRun => "verify.run",
        }
    }
}

fn peer_refusal(
    gate: PeerGate,
    available: &str,
    package: Option<&str>,
    step: Option<u32>,
    message: &str,
    next: &str,
) -> ApiError {
    let mut details = serde_json::json!({
        "backend": "peer",
        "method": gate.method(),
        "available": available,
        "package": package,
    });
    if let Some(step) = step {
        details["step"] = serde_json::json!(step);
    }
    ApiError::invalid(crate::i18n::tr(message))
        .with_next(crate::i18n::tr(next))
        .with_details(details)
}

/// A definition asks for sound, and a target has none on this host yet. Said
/// before the user is asked about a card that reaches out.
pub(super) fn no_sound_on_this_host() -> ApiError {
    ApiError::new(
        ErrorCode::SysembleHostUnsupported,
        format!("sound: {}", tr("Linux 宿主上的平级被测机还没有声音")),
    )
    .with_next(tr("去掉 `sound: true`"))
}

/// The first row of the MP2 refusal table: a `check/v2` definition that
/// names a peer target (it is a definition-level refusal, with no step).
pub(super) fn check_v2_peer_refusal(gate: PeerGate) -> ApiError {
    peer_refusal(
        gate,
        "later",
        None,
        None,
        "平级被测机还不能用在 `check/v2` 里",
        "改用 `check/v1`，只写一台被测机",
    )
}

/// The first step-level row of the MP2 refusal table that `definition`
/// hits for a peer `target` (MP2 contract item 2), in step order: the
/// first step that matches, and within it the first row that matches.
/// `None` when no row does (a `verify.run` then refuses for its own
/// reason; a `check.run` may go on). `reads_screens`: whether this host has
/// anything that reads text off a picture.
pub(super) fn peer_step_refusal(
    gate: PeerGate,
    definition: &CheckDefinition,
    target: &TargetDefinition,
    reads_screens: bool,
) -> Option<ApiError> {
    let no_way_in = target.network() != Some(PeerNetworkMode::Ssh)
        || !target
            .access
            .as_ref()
            .is_some_and(|access| access.ssh.is_some());
    for (position, step) in definition.steps.iter().enumerate() {
        let number = u32::try_from(position)
            .unwrap_or(u32::MAX)
            .saturating_add(1);
        let into_or_out_of_the_target = match step {
            CheckStep::Copy(_) | CheckStep::Sbom(_) => true,
            // A peer target has no text buffer, so its text is only read
            // off its picture. Where nothing does that, the step would wait
            // for nothing and fail the target for it.
            CheckStep::Wait(wait) if wait.text.is_some() && !reads_screens => {
                return Some(peer_refusal(
                    gate,
                    "later",
                    None,
                    Some(number),
                    "这台宿主没有识别画面文字的程序，这一步等不到画面上的字",
                    "改用 `wait serial`，或在 Mac 上执行这份检验",
                ));
            }
            CheckStep::Assert(assert) => match assert.kind() {
                Some(AssertKind::Text) => {
                    return Some(peer_refusal(
                        gate,
                        "never",
                        None,
                        Some(number),
                        "平级被测机没有文本缓冲区，画面上的字只能识别，这一步得不到“通过”",
                        "改用 `assert serial`，或用 `emulated` 判定画面上的字",
                    ));
                }
                // A look from outside comes through the same card.
                Some(AssertKind::Exec | AssertKind::FileSha256 | AssertKind::Probe) => true,
                _ => false,
            },
            _ => false,
        };
        if !into_or_out_of_the_target {
            continue;
        }
        // The same answer at both entries (MP2b contract item 2): a sealed
        // verdict goes in from a checker machine, by the same way in.
        if no_way_in {
            return Some(peer_refusal(
                gate,
                "never",
                None,
                Some(number),
                "这台被测机没有进出的通道",
                "log in at its serial console (`target input --to serial`); for SSH, remove `network: none` and write `access.ssh`",
            ));
        }
    }
    None
}

/// A `verify.run` whose peer target has disks beside its main one: a
/// verdict puts one disk in place, and leaving one out would judge another
/// machine than the one defined (design 0031 §6.2).
pub(super) fn verdict_disks_refusal() -> ApiError {
    peer_refusal(
        PeerGate::VerifyRun,
        "later",
        None,
        None,
        "平级被测机的封闭判定还不能带额外的盘",
        "去掉定义里的 `disks`，或先用自测（`check.run`）",
    )
}

impl Supervisor {
    pub(super) fn peer_host(&self) -> Arc<dyn peer::PeerHost> {
        self.config.peer_host.clone().unwrap_or_else(|| {
            Arc::new(super::helper::HelperPeerHost {
                program: self.config.helper_program.clone(),
                windows: Arc::clone(&self.windows),
                window_program: self.config.window_program.clone(),
            })
        })
    }

    /// Whether target `target` of workspace `name` is a peer target, by its
    /// record. No record, or one that cannot be read: not one.
    pub(super) fn is_peer_target(&self, name: &str, target: &str) -> bool {
        TargetStore::new(&self.targets_root().join(name), target)
            .load()
            .ok()
            .flatten()
            .is_some_and(|record| record.is_peer())
    }

    /// The driver of peer target `target` of workspace `name`. `repo` is
    /// where its image is taken from, for starting a new one.
    pub(super) fn peer_driver(
        &self,
        name: &str,
        target: &str,
        repo: Option<PathBuf>,
    ) -> PeerDriver {
        let store = TargetStore::new(&self.targets_root().join(name), target);
        PeerDriver::new(
            store.dir(),
            repo,
            &format!("{name}/{target}"),
            Arc::clone(&self.peers),
            self.peer_host(),
        )
        .with_socket_stem(HomeLayout::new(&self.config.home).peer_socket_stem())
        .with_window(Arc::clone(&self.windows), WindowKey::target(name, target))
        .with_local_images(Arc::clone(&self.local_images))
        .with_gb(self.config.disk_gb)
    }

    /// The driver of a verdict's own peer target. Its directory is
    /// `runners/<id>/peer` (the argument is `runners/<id>`), its disk has
    /// been put in place from the artifact store, and it has no network
    /// card, no way into a workspace and no place in the window ledger. A
    /// verdict with a checker gives it a card and that way in on top.
    pub(super) fn peer_verdict_driver(&self, runner_dir: &Path, label: &str) -> PeerDriver {
        PeerDriver::new(
            runner_dir,
            None,
            label,
            Arc::clone(&self.peers),
            self.peer_host(),
        )
        .with_socket_stem(HomeLayout::new(&self.config.home).peer_socket_stem())
        .preloaded()
    }

    /// Refuse `method` on target `target` of workspace `name` when that is
    /// a peer target that does not have it (MP contract item 5): before
    /// anything is reserved, made or started.
    pub(super) fn refuse_on_peer(
        &self,
        name: &str,
        target: &str,
        method: &str,
    ) -> Result<(), ApiError> {
        self.refuse_on_suspended_target(name, target, method)?;
        match peer::refusal(method) {
            Some(refusal) if self.is_peer_target(name, target) => Err(refusal),
            None if peer::NEED_A_WAY_IN.contains(&method) && self.is_peer_target(name, target) => {
                // A way in is a network card and `access.ssh` (MP contract
                // item 11). A definition that cannot be read is left to the
                // call to report.
                let store = TargetStore::new(&self.targets_root().join(name), target);
                let no_way_in = store
                    .definition()
                    .ok()
                    .and_then(|text| parse_definition(&text).ok())
                    .is_some_and(|definition| {
                        definition.network() != Some(PeerNetworkMode::Ssh)
                            || !definition
                                .access
                                .as_ref()
                                .is_some_and(|access| access.ssh.is_some())
                    });
                if no_way_in {
                    Err(peer::no_way_in(method))
                } else {
                    Ok(())
                }
            }
            _ => Ok(()),
        }
    }

    /// The machines beside the workspaces that take memory, or are about to
    /// (see [`crate::target::peer::room`]): they are in the host's memory
    /// budget, not in its count of workspaces.
    fn machine_takers(&self) -> Vec<Occupant> {
        let mut takers = self.peers.takers();
        takers.extend(self.verifiers.occupants());
        takers
    }

    /// The workspaces in the budget but `except`: the active ones, and those
    /// whose `env.up` was let in and has not written its record yet.
    fn workspace_takers(&self, except: Option<&str>) -> Vec<(String, u64)> {
        let mut takers: BTreeMap<String, (String, u64)> = self
            .starting_workspaces
            .occupants()
            .into_iter()
            .map(|one| (one.label.clone(), (one.said(), one.memory_mb)))
            .collect();
        takers.extend(
            self.records()
                .values()
                .filter(|record| record.is_active())
                .map(|record| (record.name.clone(), (record.name.clone(), record.memory_mb))),
        );
        if let Some(name) = except {
            takers.remove(name);
        }
        takers.into_values().collect()
    }

    /// No other start gets between a budget check and the room it leads to
    /// while this is held.
    fn starting_gate(&self) -> MutexGuard<'_, ()> {
        self.starting_gate
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Whether one more virtual machine counted in the budget (a workspace,
    /// a verifier) with `adding_memory_mb` fits: the active workspaces but
    /// `except` are counted and take memory, the peer targets and the
    /// validation machine take memory only.
    pub(super) fn budget_fits(
        &self,
        except: Option<&str>,
        adding_memory_mb: u64,
    ) -> Result<(), ApiError> {
        self.fits_beside(except, self.machine_takers(), adding_memory_mb, true)
    }

    fn fits_beside(
        &self,
        except: Option<&str>,
        machines: Vec<Occupant>,
        adding_memory_mb: u64,
        adds_one: bool,
    ) -> Result<(), ApiError> {
        super::budget::check_with(
            self.config.limits,
            &as_refs(&self.workspace_takers(except)),
            &as_refs(&said(machines)),
            adding_memory_mb,
            adds_one,
        )
    }

    /// What a verdict on emulated targets asks before it asks for the one
    /// place there is for a verdict: whether its verifier would fit. A
    /// validation machine under way is left out, because beside one there is
    /// no verdict whatever the memory, and the answer to that is busy.
    pub(super) fn verifier_would_fit(&self, memory_mb: u64) -> Result<(), ApiError> {
        self.fits_beside(None, self.peers.takers(), memory_mb, true)
    }

    /// [`validation_room`](Self::validation_room) for a verdict on emulated
    /// targets that has its place and no job yet.
    pub(super) fn verifier_room(&self, memory_mb: u64) -> Result<Room, ApiError> {
        self.validation_room(&new_verdict_label(), memory_mb, true)
    }

    /// Room in the host's memory for the validation machine, checked and
    /// held under `label` in one step. What `label` holds already is not
    /// counted against it: a verdict holds its verifier's room before it
    /// starts one. It takes no place in the count of workspaces; whether
    /// there must be one left is `adds_one` (a verdict asks, a comparison
    /// never did).
    pub(crate) fn validation_room(
        &self,
        label: &str,
        memory_mb: u64,
        adds_one: bool,
    ) -> Result<Room, ApiError> {
        let _gate = self.starting_gate();
        let mut machines = self.machine_takers();
        machines.retain(|one| one.label != label);
        self.fits_beside(None, machines, memory_mb, adds_one)?;
        Ok(self.verifiers.hold(label, memory_mb, Stage::Starting))
    }

    /// [`budget_fits`](Self::budget_fits) for workspace `name`, and its
    /// place in the budget from now until the room is dropped, in one step.
    pub(super) fn room_for_workspace(&self, name: &str, memory_mb: u64) -> Result<Room, ApiError> {
        let _gate = self.starting_gate();
        self.budget_fits(Some(name), memory_mb)?;
        Ok(self
            .starting_workspaces
            .hold(name, memory_mb, Stage::Starting))
    }

    /// Room in the host's memory for one more machine that takes no place in
    /// the count of workspaces, checked and held under `label` in one step.
    /// What `label` holds already is not counted against it. `for_verdict`:
    /// a validation machine under way is not either, as in
    /// [`verifier_would_fit`](Self::verifier_would_fit); the caller asks for
    /// the place next.
    fn reserve_peer(
        &self,
        label: &str,
        memory_mb: u64,
        for_verdict: bool,
    ) -> Result<Room, ApiError> {
        let _gate = self.starting_gate();
        let mut machines = if for_verdict {
            self.peers.takers()
        } else {
            self.machine_takers()
        };
        machines.retain(|one| one.label != label);
        self.fits_beside(None, machines, memory_mb, false)
            .map_err(|error| {
                let message = format!("{}; {OTHER_MACHINES}", error.message);
                ApiError::new(error.code, message).with_next(
                    "stop a workspace or another peer target first, or give this target less memory",
                )
            })?;
        Ok(self.peers.rooms().hold(label, memory_mb, Stage::Starting))
    }

    /// The room of a verdict's own machine with `memory_mb`, and of the
    /// checker beside it if there is one (MP2 contract item 8): memory only,
    /// not a place in the count of machines. The words are the peer target's
    /// own. Held for the whole verdict, from before there is a job.
    pub(super) fn peer_verdict_room(
        &self,
        memory_mb: u64,
        with_checker: bool,
    ) -> Result<VerdictRoom, ApiError> {
        let checker_mb = if with_checker { checker::MEMORY_MB } else { 0 };
        let machine = self.reserve_peer(&new_verdict_label(), memory_mb + checker_mb, true)?;
        Ok(VerdictRoom {
            machine,
            memory_mb,
            with_checker,
        })
    }

    /// Room for the machine that looks at a disk, held for the whole of the
    /// job that wants it, from before there is one: memory only, not a place
    /// in the count of machines. `for_verdict` as in
    /// [`reserve_peer`](Self::reserve_peer).
    pub(super) fn reader_room(&self, for_verdict: bool) -> Result<Room, ApiError> {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        // Several may be asked for at once: each has a number until its job
        // names it.
        let label = reader_label(&format!("new-{}", NEXT.fetch_add(1, Ordering::Relaxed)));
        self.reserve_peer(&label, reader::MEMORY_MB, for_verdict)
            .map_err(|error| {
                error.with_next(format!(
                    "stop a workspace or a peer target first: the machine that reads the disk takes {} MiB",
                    reader::MEMORY_MB
                ))
            })
    }

    /// Whether a peer target `target` of workspace `name` with `memory_mb`
    /// may start (MP contract item 6), and its room, to be held until it has
    /// started. `new`: it is not there yet, so it must also fit among the
    /// peer targets of the workspace. The two are told apart, each with its
    /// own message.
    pub(super) fn peer_room(
        &self,
        name: &str,
        target: &str,
        memory_mb: u64,
        new: bool,
        roster: &Roster,
    ) -> Result<Room, ApiError> {
        if new {
            let others: Vec<String> = roster
                .records()
                .unwrap_or_default()
                .into_iter()
                .filter(|(other, record)| {
                    other != target && record.as_ref().is_some_and(|record| record.is_peer())
                })
                .map(|(other, _)| other)
                .collect();
            if others.len() >= PEERS_PER_WORKSPACE {
                return Err(ApiError::new(
                    ErrorCode::SysembleBudgetExceeded,
                    format!(
                        "workspace `{name}` already has {PEERS_PER_WORKSPACE} peer targets ({}); that is as many as one workspace may have",
                        others.join(", ")
                    ),
                )
                .with_next(format!(
                    "remove one first: sysemble target down {name} --name {}",
                    others[0]
                )));
            }
        }
        self.reserve_peer(&format!("{name}/{target}"), memory_mb, false)
    }

    /// Whether an installation machine with `memory_mb` may start (design
    /// 0031 §5): counted like a peer target, under the label its driver has.
    /// To be held until it has started.
    pub(super) fn install_room(&self, label: &str, memory_mb: u64) -> Result<Room, ApiError> {
        self.reserve_peer(label, memory_mb, false)
    }

    /// Stop every peer target of workspace `name`, keeping each (its
    /// workspace stopped: contract item 8).
    pub(super) fn stop_peers(&self, name: &str) {
        let Ok(roster) = Roster::open(&self.targets_root(), name) else {
            return;
        };
        for (target, record) in roster.records().unwrap_or_default() {
            let Some(record) = record.filter(|record| record.is_peer()) else {
                continue;
            };
            self.close_forwards(name, Some(&target), ForwardEnd::Stop);
            // The one driver not handed out by `peer_driver_for`: stopping
            // a peer target needs neither its network card nor its reach
            // into the workspace's tool, so there is nothing to choose by
            // definition here.
            let driver = self.peer_driver(name, &target, None);
            let _ = driver.down(&record.instance, true, StopReason::Cut);
            self.windows.reset(&WindowKey::target(name, &target));
        }
    }

    /// Remove what peer targets left behind that no record names (MP
    /// contract item 3). Called when the supervisor starts: nothing runs yet.
    pub(super) fn sweep_peers(&self) -> Vec<PathBuf> {
        let mut removed = HomeLayout::new(&self.config.home).sweep_peer_sockets();
        removed.extend(peer::sweep(
            &self.targets_root(),
            &|target_dir, instance| {
                let (Some(parent), Some(target)) = (
                    target_dir.parent(),
                    target_dir.file_name().and_then(|name| name.to_str()),
                ) else {
                    return false;
                };
                TargetStore::new(parent, target)
                    .load()
                    .ok()
                    .flatten()
                    .is_some_and(|record| record.is_peer() && record.instance.as_str() == instance)
            },
        ));
        removed
    }
}

/// The memory held for a verdict, from before there is a job for it.
pub(super) struct VerdictRoom {
    /// Until there is a job: for the checker as well.
    machine: Room,
    memory_mb: u64,
    with_checker: bool,
}

impl VerdictRoom {
    /// The job has begun: from now on each of its machines has its room
    /// under its own name, for as long as the result is held.
    pub(super) fn of_job(self, job: &str, supervisor: &Supervisor) -> (Room, Option<Room>) {
        let rooms = supervisor.peers.rooms();
        // The new ones first, so that at no moment less is held; and no
        // check in between, which would see both.
        let _gate = supervisor.starting_gate();
        let checker = self
            .with_checker
            .then(|| rooms.hold(&checker_label(job), checker::MEMORY_MB, Stage::Kept));
        let machine = rooms.hold(&verdict_label(job), self.memory_mb, Stage::Kept);
        drop(self.machine);
        (machine, checker)
    }
}

/// What a verdict goes by until there is a job to name it by. Only one is
/// made at a time, but two may ask at once: each has a number.
fn new_verdict_label() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    format!("verdict:new-{}", NEXT.fetch_add(1, Ordering::Relaxed))
}

/// What the machine a verdict judges goes by, or the verifier its targets
/// are emulated in.
pub(super) fn verdict_label(job: &str) -> String {
    format!("verdict:{job}")
}

/// The verdict's job has begun: its verifier's room goes by the job from now
/// on, whether the verifier is there at this moment or not.
pub(super) fn kept_for_verdict(room: &Room, job: &str) {
    room.becomes(&verdict_label(job), Stage::Kept);
}

/// What the machine that compares two disks for `job` goes by (`env.diff`,
/// `review.diff`).
pub(crate) fn comparison_label(job: &str) -> String {
    format!("diff:{job}")
}

/// What a verdict's checker goes by.
pub(super) fn checker_label(job: &str) -> String {
    format!("checker:{job}")
}

/// What the machine that looks at a disk for `job` goes by.
pub(super) fn reader_label(job: &str) -> String {
    format!("reader:{job}")
}

/// The job that looks at a disk has begun: the room goes by it from now on,
/// whether a reader is there at this moment or not.
pub(super) fn kept_for_reader(room: &Room, job: &str) {
    room.becomes(&reader_label(job), Stage::Kept);
}

fn said(takers: Vec<Occupant>) -> Vec<(String, u64)> {
    takers
        .into_iter()
        .map(|one| (one.said(), one.memory_mb))
        .collect()
}

fn as_refs(list: &[(String, u64)]) -> Vec<(&str, u64)> {
    list.iter()
        .map(|(name, memory)| (name.as_str(), *memory))
        .collect()
}
