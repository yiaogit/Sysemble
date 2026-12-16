//! Peer targets as the supervisor sees them (MP contract items 5, 6, 8):
//! which driver a target gets, what a peer target may not be asked, the room
//! it takes in the host's budget, and that none outlives its workspace or
//! the runtime.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use sysemble_api::{
    ApiError, AssertKind, CheckDefinition, CheckStep, ErrorCode, PeerNetworkMode, TargetDefinition,
};

use super::Supervisor;
use crate::home::HomeLayout;
use crate::target::peer::{self, PeerDriver};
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
    fn method(self) -> &'static str {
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
/// reason; a `check.run` may go on).
pub(super) fn peer_step_refusal(
    gate: PeerGate,
    definition: &CheckDefinition,
    target: &TargetDefinition,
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
            CheckStep::Copy(_) => true,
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
                Some(AssertKind::Exec | AssertKind::FileSha256) => true,
                _ => false,
            },
            _ => false,
        };
        if !into_or_out_of_the_target {
            continue;
        }
        match gate {
            PeerGate::VerifyRun => {
                return Some(peer_refusal(
                    gate,
                    "later",
                    Some("P2b"),
                    Some(number),
                    "平级被测机的封闭判定还不能进被测系统（P2b）",
                    "先在自测里做这一步，或改用 `emulated` 判定",
                ));
            }
            PeerGate::CheckRun if no_way_in => {
                return Some(peer_refusal(
                    gate,
                    "never",
                    None,
                    Some(number),
                    "这台被测机没有进出的通道",
                    "log in at its serial console (`target input --to serial`); for SSH, remove `network: none` and write `access.ssh`",
                ));
            }
            PeerGate::CheckRun => {}
        }
    }
    None
}

impl Supervisor {
    fn peer_host(&self) -> Arc<dyn peer::PeerHost> {
        self.config.peer_host.clone().unwrap_or_else(|| {
            Arc::new(super::helper::HelperPeerHost {
                program: self.config.helper_program.clone(),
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
    }

    /// The driver of a verdict's own peer target. Its directory is
    /// `runners/<id>/peer` (the argument is `runners/<id>`), its disk has
    /// been put in place from the artifact store, and it has no network
    /// card and no way into a workspace.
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

    /// The running peer targets and the memory each was given, by
    /// `workspace/target`: they are in the host's memory budget, not in its
    /// count of workspaces.
    pub(super) fn peer_occupants(&self) -> Vec<(String, u64)> {
        self.peers.occupants()
    }

    /// Whether one more virtual machine counted in the budget (a workspace,
    /// a verifier) with `adding_memory_mb` fits: the active workspaces but
    /// `except` are counted and take memory, the running peer targets take
    /// memory only.
    pub(super) fn budget_fits(
        &self,
        except: Option<&str>,
        adding_memory_mb: u64,
    ) -> Result<(), ApiError> {
        let workspaces: Vec<(String, u64)> = self
            .records()
            .values()
            .filter(|record| record.is_active() && Some(record.name.as_str()) != except)
            .map(|record| (record.name.clone(), record.memory_mb))
            .collect();
        let peers = self.peer_occupants();
        super::budget::check_with(
            self.config.limits,
            &as_refs(&workspaces),
            &as_refs(&peers),
            adding_memory_mb,
            true,
        )
    }

    /// Whether a verdict's peer target with `memory_mb` fits the host's
    /// budget (MP2 contract item 8): it takes memory only, not a place in
    /// the count of machines. The words are the peer target's own.
    pub(super) fn peer_verdict_room(&self, memory_mb: u64) -> Result<(), ApiError> {
        let workspaces: Vec<(String, u64)> = self
            .records()
            .values()
            .filter(|record| record.is_active())
            .map(|record| (record.name.clone(), record.memory_mb))
            .collect();
        let peers = self.peer_occupants();
        super::budget::check_with(
            self.config.limits,
            &as_refs(&workspaces),
            &as_refs(&peers),
            memory_mb,
            false,
        )
        .map_err(|error| {
            let message = format!("{}; {OTHER_MACHINES}", error.message);
            ApiError::new(error.code, message).with_next(
                "stop a workspace or another peer target first, or give this target less memory",
            )
        })
    }

    /// Whether a peer target `target` of workspace `name` with `memory_mb`
    /// may start (MP contract item 6). `new`: it is not there yet, so it
    /// must also fit among the peer targets of the workspace. The two are
    /// told apart, each with its own message.
    pub(super) fn peer_room(
        &self,
        name: &str,
        target: &str,
        memory_mb: u64,
        new: bool,
        roster: &Roster,
    ) -> Result<(), ApiError> {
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
        let workspaces: Vec<(String, u64)> = self
            .records()
            .values()
            .filter(|record| record.is_active())
            .map(|record| (record.name.clone(), record.memory_mb))
            .collect();
        let peers: Vec<(String, u64)> = self
            .peer_occupants()
            .into_iter()
            .filter(|(label, _)| *label != format!("{name}/{target}"))
            .collect();
        super::budget::check_with(
            self.config.limits,
            &as_refs(&workspaces),
            &as_refs(&peers),
            memory_mb,
            false,
        )
        .map_err(|error| {
            let message = format!("{}; {OTHER_MACHINES}", error.message);
            ApiError::new(error.code, message).with_next(
                "stop a workspace or another peer target first, or give this target less memory",
            )
        })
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
            // The one driver not handed out by `peer_driver_for`: stopping
            // a peer target needs neither its network card nor its reach
            // into the workspace's tool, so there is nothing to choose by
            // definition here.
            let driver = self.peer_driver(name, &target, None);
            let _ = driver.down(&record.instance, true, StopReason::Cut);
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

fn as_refs(list: &[(String, u64)]) -> Vec<(&str, u64)> {
    list.iter()
        .map(|(name, memory)| (name.as_str(), *memory))
        .collect()
}
