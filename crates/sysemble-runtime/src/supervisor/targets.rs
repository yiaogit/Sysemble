//! The `target.*` methods (M2 contract L5; design 0008 §5.4).
//!
//! Before the driver is asked anything, the workspace is checked the way M1
//! checks it for a command: it has to exist (`SYSEMBLE_NOT_FOUND`), must not
//! be archived (`SYSEMBLE_PROTECTED`) and has to be ready (`SYSEMBLE_BUSY`).
//! One `target.*` call runs per workspace at a time; a second one is told to
//! retry rather than made to wait behind a start that can take many seconds.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use sysemble_api::{
    is_env_name, About, AccessChannel, ApiError, CopyDirection, ErrorCode, InputSink, LinkAction,
    TargetCheckpointResult, TargetCopyParams, TargetCopyResult, TargetDefinition, TargetDiffParams,
    TargetDiffResult, TargetDisplayParams, TargetDisplayResult, TargetDownParams, TargetDownResult,
    TargetExecParams, TargetExecResult, TargetFaultParams, TargetFaultResult, TargetFrameParams,
    TargetFrameResult, TargetInputParams, TargetInputResult, TargetLinkParams, TargetLinkResult,
    TargetListParams, TargetListResult, TargetQueryParams, TargetRestoreParams,
    TargetRestoreResult, TargetSerialParams, TargetSerialResult, TargetState, TargetStatusResult,
    TargetSummary, TargetUiResult, TargetUpParams, TargetUpResult, TargetWaitParams,
    TargetWaitResult, BALLOON_DEFAULT_TIMEOUT_S, BALLOON_TOLERANCE_MB, DEFAULT_TARGET_NAME,
    MAX_TIMEOUT_S,
};

use super::forwards::ForwardEnd;
use super::suspend_methods::Dropped;
use super::window::WindowKey;
use super::{checkpoint, Supervisor};
use crate::exec::{CapturedOutput, ExecError, ExecRequest, Executor, WorkspaceAccess};
use crate::nodes::repo::{open_root, read_small};
use crate::server::event::EventSink;
use crate::target::change::{ClockChange, LinkChange, Probe};
use crate::target::exchange::Exchange;
use crate::target::guest::{GuestDriver, ToolRunner, EXCHANGE_NAME, GUEST_EXCHANGE_DIR, STATE_DIR};
use crate::target::launch::in_workspace;
use crate::target::peer::devices::OutboundGrant;
use crate::target::reach::{self, Outcome, Reach, Reaching};
use crate::target::recognize::{HelperRecognizer, Recognizer};
use crate::target::roster::{state_dir_of, NetworkEntry, Roster};
use crate::target::saves::Keeping;
use crate::target::screen::LastReading;
use crate::target::service::{
    parse_definition, Beside, Placement, SlotChoice, Target, DEFINITION_MAX_BYTES,
};
use crate::target::store::{MadeBy, TargetStore};
use crate::target::wait::{timed_out_without_scene, wait_loop, Condition, WaitEnd, WaitState};
use crate::target::{DriverError, Instance, StatusReport, TargetDriver};

/// The guest port of a peer target's network card: a card when its
/// effective network is `ssh` (the default), none when it is `none`.
pub(super) fn peer_network_port(definition: &TargetDefinition) -> Option<u16> {
    (definition.network() == Some(sysemble_api::PeerNetworkMode::Ssh)).then(|| {
        definition
            .access
            .as_ref()
            .and_then(|access| access.ssh.as_ref())
            .map_or(22, |ssh| ssh.port())
    })
}

/// How `target.up` is called (design 0029 §3).
pub(crate) enum UpAs<'a> {
    /// Nobody said yes to a card that reaches out: a definition that wants
    /// one is refused rather than started, with it or without.
    Unasked,
    /// Only look whether starting it needs the user's yes, after every
    /// check that comes before the start; start nothing.
    Checking,
    /// The user said yes. `definition`: to the definition with this digest
    /// and to no other; `None` when the user asked in person.
    Allowed {
        grant: OutboundGrant,
        definition: Option<&'a str>,
    },
}

/// What came of it.
pub(crate) enum UpOutcome {
    Started(TargetUpResult),
    /// (`Checking`) Nothing about it needs a yes.
    NothingToAsk,
    /// (`Checking`) It would be started with a card that reaches out.
    ToAsk {
        env: String,
        target: String,
        definition: String,
    },
}

fn definition_digest(text: &[u8]) -> String {
    crate::oplog::sha256_hex(text)
}

/// `target.up` of a definition that asks for a card that reaches out, by
/// somebody whose request did not wait for the user.
fn outbound_needs_a_yes() -> ApiError {
    ApiError::new(
        ErrorCode::SysembleApprovalRequired,
        crate::i18n::tr("能出网的被测机要用户批准才能起"),
    )
    .with_next(crate::i18n::tr(
        "从命令行或接口发出请求，等用户在 App 里批准",
    ))
}

fn definition_changed() -> ApiError {
    ApiError::invalid(crate::i18n::tr("等批准期间被测机的定义变了，没有起"))
        .with_next(crate::i18n::tr("按现在的定义重新请求一次"))
}

/// What a failed call into the target was about, for a check to judge it by.
pub(super) fn about_of(outcome: &Outcome, reaching: Reaching<'_>) -> About {
    match outcome {
        Outcome::NoAccess(_) => About::NoAccess,
        // Of everything `Invalid` covers, a check can only meet one thing
        // once it is running: a file coming out that is larger than a copy
        // may move. (What goes in was looked at before the run began.)
        Outcome::Invalid(_) if matches!(reaching, Reaching::OutOf { .. }) => About::FileTooLarge,
        Outcome::ReadRefused(_) | Outcome::WriteRefused(_) => About::TargetFile,
        Outcome::SourceMissing(_) | Outcome::DestinationMissing(_) => About::WorkspaceFile,
        _ => About::Other,
    }
}

/// How long a `target.*` call waits for another one in the same workspace to
/// finish before it answers "busy". A wait holds the workspace for one short
/// round at a time, so whoever comes in between is served within moments.
const TARGET_CALL_WAIT: Duration = Duration::from_secs(5);

/// The time limit of `target.exec` and `target.copy` when none is given
/// (contract L5).
const REACH_TIMEOUT_S: u64 = 60;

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
#[cfg(test)]
fn tool_argv(args: &[String]) -> Vec<String> {
    tool_argv_of("target", args)
}

/// [`tool_argv`] for `sysemble-guest <group> <args…>`: `target`, or `net`
/// for the named networks (design 0008 §8.4).
fn tool_argv_of(group: &str, args: &[String]) -> Vec<String> {
    let mut argv = vec![
        "sudo".to_string(),
        "-n".to_string(),
        checkpoint::GUEST_TOOL.to_string(),
        group.to_string(),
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
#[cfg(test)]
fn run_tool(
    capture: &dyn Fn(&ExecRequest) -> Result<CapturedOutput, ExecError>,
    put_back: &dyn Fn() -> Result<bool, ExecError>,
    args: &[String],
    timeout: Duration,
) -> Result<CapturedOutput, ExecError> {
    run_tool_of("target", capture, put_back, args, timeout)
}

/// [`run_tool`] for `sysemble-guest <group> …`.
fn run_tool_of(
    group: &str,
    capture: &dyn Fn(&ExecRequest) -> Result<CapturedOutput, ExecError>,
    put_back: &dyn Fn() -> Result<bool, ExecError>,
    args: &[String],
    timeout: Duration,
) -> Result<CapturedOutput, ExecError> {
    let request = ExecRequest {
        argv: tool_argv_of(group, args),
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
        self.run_group("target", args, timeout)
    }

    fn run_net(&self, args: &[String], timeout: Duration) -> Result<CapturedOutput, ExecError> {
        self.run_group("net", args, timeout)
    }
}

impl ExecutorRunner {
    fn run_group(
        &self,
        group: &str,
        args: &[String],
        timeout: Duration,
    ) -> Result<CapturedOutput, ExecError> {
        run_tool_of(
            group,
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

/// The exchange directory inside a workspace's control directory, where
/// the tool's inputs and outputs are passed.
fn exchange_of(access: &WorkspaceAccess) -> Result<Exchange, DriverError> {
    let control = access.control_dir.as_path();
    match (
        control.parent(),
        control.file_name().and_then(|name| name.to_str()),
    ) {
        (Some(root), Some(shared)) => {
            Exchange::open(root, shared, EXCHANGE_NAME, GUEST_EXCHANGE_DIR)
        }
        _ => Err(DriverError::malformed(
            "the workspace has no control directory",
        )),
    }
}

/// Where the tool keeps the files of its calls into peer targets (their
/// SSH control sockets), in the workspace.
const PEER_REACH_STATE_DIR: &str = "/var/tmp/sysemble-target/peer";

/// Reaching a peer target from its workspace (MP contract item 11, revision
/// 2): the target's socket file is forwarded into the workspace, and the
/// workspace's own tool logs in through it — the same tool, login and
/// limits as for an emulated target.
struct WorkspaceReach {
    executor: Arc<dyn Executor>,
    access: WorkspaceAccess,
    /// The tool on the host, or why there is none.
    tool: Result<PathBuf, String>,
    /// The workspace, for the record of where the tool is in place.
    name: String,
    tool_ready: Arc<std::sync::Mutex<std::collections::BTreeSet<String>>>,
}

impl crate::target::peer::PeerReach for WorkspaceReach {
    fn forward(
        &self,
        mark: &str,
        local: &Path,
    ) -> Result<(String, crate::exec::Forward), DriverError> {
        let remote = format!(
            "{}/peer-{mark}.sock",
            self.executor.socket_dir(&self.access)
        );
        self.executor
            .forward_socket(&self.access, &remote, local)
            .map(|forward| (remote, forward))
            .map_err(|error| {
                DriverError::new(
                    crate::target::DriverErrorKind::Unreachable,
                    format!("the way into the peer target cannot be brought into the workspace: {error}"),
                )
            })
    }

    fn tool(&self, remote: &str) -> Result<Arc<dyn TargetDriver>, DriverError> {
        let tool = self.tool.clone().map_err(|message| {
            DriverError::new(crate::target::DriverErrorKind::Internal, message)
        })?;
        let ready = self
            .tool_ready
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .contains(&self.name);
        if !ready {
            self.executor
                .deliver_tool(&self.access, &tool, checkpoint::GUEST_TOOL)
                .map_err(|error| {
                    DriverError::new(
                        crate::target::DriverErrorKind::Unreachable,
                        format!("cannot deliver sysemble-guest: {error}"),
                    )
                })?;
            self.tool_ready
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .insert(self.name.clone());
        }
        let driver = GuestDriver::new(
            Box::new(ExecutorRunner {
                executor: Arc::clone(&self.executor),
                access: self.access.clone(),
                tool,
            }),
            exchange_of(&self.access)?,
        )
        .with_state_dir(PEER_REACH_STATE_DIR)
        .with_via(remote);
        Ok(Arc::new(driver))
    }
}

/// Put `name` among the workspaces with a call in progress, waiting up to
/// `patience` for a call that is in progress there to end. `false`: it did
/// not end in time, and nothing was claimed.
fn claim_within(
    calls: &std::sync::Mutex<std::collections::BTreeSet<String>>,
    name: &str,
    patience: Duration,
) -> bool {
    let started = std::time::Instant::now();
    loop {
        let claimed = calls
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(name.to_string());
        if claimed {
            return true;
        }
        if started.elapsed() >= patience {
            return false;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Marks a workspace as having a `target.*` call in progress.
pub(super) struct TargetCall<'a> {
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
    pub(super) fn targets_root(&self) -> std::path::PathBuf {
        self.config.home.join("targets")
    }

    /// Drop what the host knows about the targets and networks of `name`.
    /// Called when the workspace's disk is replaced or the workspace goes
    /// away (restore, reset, removal, archiving) and when the runtime
    /// recovers: what the targets ran on is not there any more, or may not
    /// be the disk they were made on. A state directory the disk may still
    /// carry is cleared by the driver the next time one is created.
    pub(crate) fn forget_target(&self, name: &str) {
        // A peer target's disk is in there: its machine goes first.
        self.stop_peers(name);
        let _ = TargetStore::new(&self.targets_root(), name).remove();
        self.machine_gone(name);
    }

    /// The workspace's machine stopped, its disk kept (contract N5, N14
    /// item 15): every target in it is stopped and stays, with its record,
    /// its definition and the networks of the workspace, to be started
    /// again with `target.up` once the workspace is up. The state
    /// directories are on that disk; the bridges and taps went with the
    /// machine and are made again before a target that needs them starts.
    pub(crate) fn stop_targets(&self, name: &str) {
        // Its peer targets run on the host, not in it, and stop with it all
        // the same (MP contract item 8).
        self.stop_peers(name);
        if let Ok(roster) = Roster::open(&self.targets_root(), name) {
            for (target, record) in roster.records().unwrap_or_default() {
                let Some(mut record) = record else { continue };
                if record.state != sysemble_api::TargetState::Stopped {
                    record.state = sysemble_api::TargetState::Stopped;
                    let _ = roster.store(&target).save(&record);
                }
            }
        }
        self.machine_gone(name);
    }

    /// The machine is going away or coming back: the tool has to be looked
    /// at again before it is next used, and what was read from the targets
    /// in it no longer holds.
    pub(super) fn machine_gone(&self, name: &str) {
        self.close_displays(name, None);
        self.forget_frame(name);
        self.target_tool_ready
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(name);
        let prefix = format!("{name}/");
        self.target_readings
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .retain(|key, _| key != name && !key.starts_with(&prefix));
    }

    /// The targets and networks of workspace `name`, an M2 target moved to
    /// `main` first (see `roster`).
    pub(super) fn roster(&self, name: &str) -> Result<Roster, ApiError> {
        Roster::open(&self.targets_root(), name).map_err(|error| {
            ApiError::internal(format!(
                "what is kept about the targets of `{name}` cannot be read: {error}"
            ))
        })
    }

    /// The workspace a `target.*` call means and which of its targets
    /// (contract N4): the one `asked` names, else the only one there is,
    /// else `main` — whose absence each method answers as in M2.
    pub(super) fn addressed(
        &self,
        env: Option<&str>,
        session: &str,
        asked: Option<&str>,
    ) -> Result<(String, String), ApiError> {
        let name = self.resolve_for_operation(env, session)?;
        let target = self
            .roster(&name)?
            .resolve(asked)?
            .unwrap_or_else(|| DEFAULT_TARGET_NAME.to_string());
        Ok((name, target))
    }

    /// Every target of workspace `name` but `except`, as starting one needs
    /// to know them: whether it runs is asked of the driver. One the driver
    /// cannot answer for is counted as running.
    pub(super) fn beside(
        &self,
        name: &str,
        roster: &Roster,
        access: &WorkspaceAccess,
        except: &str,
    ) -> Result<Vec<Beside>, ApiError> {
        let records = roster.records().map_err(|error| {
            ApiError::internal(format!(
                "the targets of workspace `{name}` cannot be listed: {error}"
            ))
        })?;
        let mut beside = Vec::new();
        for (other, record) in records {
            if other == except {
                continue;
            }
            let Some(record) = record else {
                return Err(ApiError::internal(format!(
                    "the record of target `{other}` in workspace `{name}` cannot be read"
                ))
                .with_next(format!(
                    "remove what is left of it: sysemble target down {name} --name {other}"
                )));
            };
            let driver = self.target_driver(name, &other, access)?;
            let running = match driver.status(&record.instance) {
                Ok(StatusReport::Present(status)) => status.running,
                Ok(StatusReport::Absent) => false,
                Err(_) => true,
            };
            beside.push(Beside {
                name: other,
                running,
                // A peer target runs on the host: it takes none of the
                // workspace's memory.
                memory_mb: if record.is_peer() {
                    0
                } else {
                    record.memory_mb
                },
                nics: record.nics,
            });
        }
        Ok(beside)
    }

    /// Start target `target` of workspace `name` for a self-test (design
    /// 0013 §10.4): placed the way `target.up` places one — its number, the
    /// networks it joins made first, the memory of the targets that run —
    /// with its clock moved first by `clocks`. Called with the target call
    /// of the workspace held (from inside `with_target`).
    pub(super) fn start_for_check(
        &self,
        name: &str,
        target: &Target<'_>,
        hosting_memory_mb: u64,
        text: &[u8],
        clocks: Vec<ClockChange>,
    ) -> Result<(), ApiError> {
        let (record, access) = self.ready_access(name)?;
        let roster = self.roster(name)?;
        let which = target.store.target_name().to_string();
        let networks = roster.networks().map_err(|error| {
            ApiError::internal(format!(
                "the networks of workspace `{name}` cannot be read: {error}"
            ))
        })?;
        let beside = self.beside(name, &roster, &access, &which)?;
        let next = || roster.slot_for_new();
        let placement = Placement {
            hosting_memory_mb,
            place: &in_workspace,
            slot: match target.store.load().ok().flatten() {
                Some(existing) => SlotChoice::Known(existing.slot),
                None => SlotChoice::Next(&next),
            },
            networks: &networks,
            beside,
            clocks,
        };
        let definition = parse_definition(text).ok();
        match definition
            .as_ref()
            .filter(|definition| definition.is_peer())
        {
            Some(definition) => {
                let repo = (!record.repo.host.is_empty()).then(|| PathBuf::from(&record.repo.host));
                let driver = self.peer_driver_for(
                    name,
                    &which,
                    &access,
                    peer_network_port(definition),
                    repo,
                );
                let target = Target {
                    name: target.name,
                    store: target.store.clone(),
                    driver: driver.as_ref(),
                };
                target
                    .up_placed(text, &placement, MadeBy::Check)
                    .map(|_| ())
            }
            None => target
                .up_placed(text, &placement, MadeBy::Check)
                .map(|_| ()),
        }
    }

    /// Start the stopped target of a self-test again, on its own disks (a
    /// `boot` after a power cut): beside the other targets of the
    /// workspace, its networks made again as registered (contract N5).
    pub(super) fn start_again_for_check(
        &self,
        name: &str,
        target: &Target<'_>,
        hosting_memory_mb: u64,
    ) -> Result<(), ApiError> {
        let (_record, access) = self.ready_access(name)?;
        let roster = self.roster(name)?;
        let which = target.store.target_name().to_string();
        let networks = roster.networks().map_err(|error| {
            ApiError::internal(format!(
                "the networks of workspace `{name}` cannot be read: {error}"
            ))
        })?;
        let beside = self.beside(name, &roster, &access, &which)?;
        let slot = match target.store.load().ok().flatten() {
            Some(existing) => existing.slot,
            None => return Err(target.no_target()),
        };
        let placement = Placement {
            hosting_memory_mb,
            place: &in_workspace,
            slot: SlotChoice::Known(slot),
            networks: &networks,
            beside,
            clocks: Vec::new(),
        };
        target.up_again_placed(None, &placement).map(|_| ())
    }

    /// Connect from the probe of network `net` of workspace `name` to
    /// `address`:`port` (contract N9, the port assertion). The address must
    /// be one a target may have on that network.
    pub(crate) fn probe_in(
        &self,
        name: &str,
        net: &str,
        address: &str,
        port: u16,
        timeout: Duration,
    ) -> Result<Probe, ApiError> {
        let (_record, access) = self.ready_access(name)?;
        let book = self.roster(name)?.networks().map_err(|error| {
            ApiError::internal(format!(
                "the networks of workspace `{name}` cannot be read: {error}"
            ))
        })?;
        let Some(entry) = book.get(net) else {
            return Err(ApiError::new(
                ErrorCode::SysembleNotFound,
                format!("workspace `{name}` has no network `{net}`"),
            ));
        };
        let subnet = entry.subnet().ok_or_else(|| {
            ApiError::internal(format!(
                "the record of network `{net}` has a subnet that is not one"
            ))
        })?;
        let parsed: std::net::Ipv4Addr = address
            .parse()
            .map_err(|_| ApiError::invalid(format!("`{address}` is not an IPv4 address")))?;
        if !subnet.is_target_address(parsed) {
            return Err(ApiError::invalid(format!(
                "`{address}` is not an address a target can have on `{net}` ({})",
                entry.subnet
            )));
        }
        let driver = self.target_driver(name, DEFAULT_TARGET_NAME, &access)?;
        driver
            .net_probe(entry.id, parsed, port, timeout)
            .map_err(crate::target::service::common)
    }

    /// Make the named networks of a self-test anew (design 0013 §10.4):
    /// each one the definition names is taken down and made again, recorded
    /// as the self-test's; on the first execution of the job, the networks
    /// an earlier self-test left that nobody is on go too. A network of the
    /// same name that an agent made is not touched: that is an error.
    pub(super) fn networks_for_check(
        &self,
        name: &str,
        wanted: &[(String, String)],
        first: bool,
    ) -> Result<(), ApiError> {
        let (_record, access) = self.ready_access(name)?;
        let _call = self.begin_target_call(name)?;
        let roster = self.roster(name)?;
        let unreadable = |error: std::io::Error| {
            ApiError::internal(format!(
                "the networks of workspace `{name}` cannot be read or written: {error}"
            ))
        };
        let mut book = roster.networks().map_err(unreadable)?;
        let driver = self.target_driver(name, DEFAULT_TARGET_NAME, &access)?;
        let wanted_names: Vec<&str> = wanted.iter().map(|(net, _)| net.as_str()).collect();
        let mut going: Vec<NetworkEntry> = Vec::new();
        for entry in &book.networks {
            let named = wanted_names.contains(&entry.name.as_str());
            if named && entry.made_by == MadeBy::Agent {
                return Err(ApiError::new(
                    ErrorCode::SysembleBusy,
                    format!(
                        "workspace `{name}` has a network `{}` that a self-test did not make",
                        entry.name
                    ),
                )
                .with_next(format!(
                    "remove it first: sysemble net rm {name} {}",
                    entry.name
                )));
            }
            let left_over = first
                && entry.made_by == MadeBy::Check
                && roster.users_of(&entry.name).map_err(unreadable)?.is_empty();
            if named || left_over {
                going.push(entry.clone());
            }
        }
        for entry in &going {
            driver
                .net_down(entry.id)
                .map_err(crate::target::service::common)?;
            book.networks.retain(|other| other.name != entry.name);
        }
        roster.save_networks(&book).map_err(unreadable)?;
        for (net, subnet) in wanted {
            let id = book.free_id().ok_or_else(|| {
                ApiError::new(
                    ErrorCode::SysembleBudgetExceeded,
                    format!("workspace `{name}` has no room for network `{net}`: it has four"),
                )
            })?;
            let entry = NetworkEntry {
                name: net.clone(),
                subnet: subnet.clone(),
                id,
                attach: false,
                made_by: MadeBy::Check,
            };
            let parsed = entry.subnet().ok_or_else(|| {
                ApiError::invalid(format!("network `{net}`: `{subnet}` is not a subnet"))
            })?;
            book.networks.push(entry);
            roster.save_networks(&book).map_err(unreadable)?;
            driver
                .net_up(&crate::target::driver::NetUp {
                    id,
                    subnet: parsed,
                    attach: false,
                })
                .map_err(|error| match error.kind {
                    crate::target::DriverErrorKind::Invalid => ApiError::invalid(format!(
                        "network `{net}` cannot be made in the workspace: {}",
                        error.message
                    )),
                    _ => crate::target::service::common(error),
                })?;
        }
        Ok(())
    }

    /// The named networks a target started by an agent is on become the
    /// agent's (contract N5): a self-test does not replace them any more.
    /// Best effort: a self-test also looks at who is on a network.
    fn adopt_networks(&self, roster: &Roster, target: &TargetStore) {
        let Ok(Some(record)) = target.load() else {
            return;
        };
        let Ok(mut book) = roster.networks() else {
            return;
        };
        let mut changed = false;
        for nic in &record.nics {
            if let Some(entry) = book.get_mut(&nic.net) {
                if entry.made_by == MadeBy::Check {
                    entry.made_by = MadeBy::Agent;
                    changed = true;
                }
            }
        }
        if changed {
            let _ = roster.save_networks(&book);
        }
    }

    pub(super) fn begin_target_call(&self, name: &str) -> Result<TargetCall<'_>, ApiError> {
        if claim_within(&self.target_calls, name, TARGET_CALL_WAIT) {
            Ok(TargetCall {
                supervisor: self,
                name: name.to_string(),
            })
        } else {
            Err(ApiError::new(
                ErrorCode::SysembleBusy,
                format!("another target operation is in progress in workspace `{name}`"),
            )
            .with_next("retry in a moment"))
        }
    }

    /// Whether anything on this host reads text off frames: the helper of a
    /// Mac does, with the system's own recognition.
    pub(super) fn reads_screens(&self) -> bool {
        self.config.recognizer.is_some() || cfg!(target_os = "macos")
    }

    /// What reads text off frames on this host: the helper's `recognize`,
    /// where there is a helper.
    pub(super) fn recognizer(&self) -> Arc<dyn Recognizer> {
        if let Some(recognizer) = &self.config.recognizer {
            return Arc::clone(recognizer);
        }
        let helper = &self.config.helper_program;
        Arc::new(HelperRecognizer::new(
            (cfg!(target_os = "macos") && helper.is_file()).then(|| helper.clone()),
        ))
    }

    /// The remembered reading of the last frame of a target: `key` is
    /// `<workspace>/<target>` (see [`Supervisor::reading_key`]).
    pub(super) fn reading_of(&self, name: &str) -> Arc<LastReading> {
        Arc::clone(
            self.target_readings
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .entry(name.to_string())
                .or_default(),
        )
    }

    /// The key of a target's remembered reading.
    pub(super) fn reading_key(target: &Target<'_>) -> String {
        format!("{}/{}", target.name, target.store.target_name())
    }

    /// The driver for a target in the machine behind `access`, with the
    /// delivered tool checked first. For a machine that is not a workspace
    /// (a sealed verifier): nothing is remembered about it.
    pub(super) fn driver_in(
        &self,
        access: &WorkspaceAccess,
    ) -> Result<Arc<dyn TargetDriver>, ApiError> {
        if let Some(driver) = &self.config.target_driver {
            return Ok(Arc::clone(driver));
        }
        self.ensure_guest_tool(access)?;
        self.driver_on(access, STATE_DIR)
    }

    /// The driver of target `target` in the machine behind `access`, whose
    /// tool [`Supervisor::driver_in`] has checked already: a sealed
    /// verifier's targets of a `check/v2` definition.
    pub(super) fn driver_beside(
        &self,
        access: &WorkspaceAccess,
        target: &str,
    ) -> Result<Arc<dyn TargetDriver>, ApiError> {
        if let Some(driver) = &self.config.target_driver {
            return Ok(if target == DEFAULT_TARGET_NAME {
                Arc::clone(driver)
            } else {
                driver.beside(target).unwrap_or_else(|| Arc::clone(driver))
            });
        }
        self.driver_on(access, &state_dir_of(target))
    }

    /// The driver of target `target` of workspace `name` (design 0008 §8.1:
    /// a state directory per target).
    pub(super) fn target_driver(
        &self,
        name: &str,
        target: &str,
        access: &WorkspaceAccess,
    ) -> Result<Arc<dyn TargetDriver>, ApiError> {
        // A peer target is not in the workspace: the tool there is involved
        // only to reach into it (MP contract item 11, revision 2), and then
        // only once it is asked to.
        if self.is_peer_target(name, target) {
            let definition = TargetStore::new(&self.targets_root().join(name), target)
                .definition()
                .ok()
                .and_then(|text| parse_definition(&text).ok());
            return Ok(self.peer_driver_for(
                name,
                target,
                access,
                definition.as_ref().and_then(peer_network_port),
                None,
            ));
        }
        self.workspace_target_driver(name, target, access)
    }

    /// The driver that works in the workspace itself: the emulated target's,
    /// and the one a peer target's file check asks directly (MP2 contract
    /// item 4).
    pub(super) fn workspace_target_driver(
        &self,
        name: &str,
        target: &str,
        access: &WorkspaceAccess,
    ) -> Result<Arc<dyn TargetDriver>, ApiError> {
        if let Some(driver) = &self.config.target_driver {
            return Ok(if target == DEFAULT_TARGET_NAME {
                Arc::clone(driver)
            } else {
                driver.beside(target).unwrap_or_else(|| Arc::clone(driver))
            });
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
        self.driver_with(access, &state_dir_of(target), true)
    }

    /// The driver of one peer target: the card its definition's effective
    /// network gives it (MP contract item 10), and the way into its
    /// workspace's tool (MP contract item 11, revision 2). Every driver
    /// handed out for a peer target comes from here (MP2 contract item 3).
    fn peer_driver_for(
        &self,
        name: &str,
        target: &str,
        access: &WorkspaceAccess,
        network_port: Option<u16>,
        repo: Option<PathBuf>,
    ) -> Arc<dyn TargetDriver> {
        // A self-test's target among them: no way out, no sound.
        self.peer_driver_with(name, target, access, network_port, repo, (None, false))
    }

    /// The same, for the start of a target somebody uses: what the user
    /// said yes to, and sound (design 0029).
    fn peer_driver_with(
        &self,
        name: &str,
        target: &str,
        access: &WorkspaceAccess,
        network_port: Option<u16>,
        repo: Option<PathBuf>,
        (outbound, sound): (Option<OutboundGrant>, bool),
    ) -> Arc<dyn TargetDriver> {
        let reach = WorkspaceReach {
            executor: Arc::clone(&self.config.executor),
            access: access.clone(),
            tool: self.guest_tool().map_err(|error| error.message),
            name: name.to_string(),
            tool_ready: Arc::clone(&self.target_tool_ready),
        };
        Arc::new(
            self.peer_driver(name, target, repo)
                .with_network(network_port)
                .with_devices(outbound, sound)
                .with_reach(Arc::new(reach)),
        )
    }

    /// The driver itself: the delivered tool run through the executor, and
    /// the exchange directory inside the machine's control directory.
    fn driver_on(
        &self,
        access: &WorkspaceAccess,
        state_dir: &str,
    ) -> Result<Arc<dyn TargetDriver>, ApiError> {
        self.driver_with(access, state_dir, false)
    }

    /// `remote_display`: whether the emulator also serves its remote
    /// display at a socket file (design 0023 §2) — for the targets of a
    /// workspace, never for a sealed verifier's.
    fn driver_with(
        &self,
        access: &WorkspaceAccess,
        state_dir: &str,
        remote_display: bool,
    ) -> Result<Arc<dyn TargetDriver>, ApiError> {
        let exchange = exchange_of(access).map_err(|error| ApiError::internal(error.message))?;
        let driver = GuestDriver::new(
            Box::new(ExecutorRunner {
                executor: Arc::clone(&self.config.executor),
                access: access.clone(),
                tool: self.guest_tool()?,
            }),
            exchange,
        )
        .with_state_dir(state_dir);
        Ok(Arc::new(if remote_display {
            driver.with_remote_display()
        } else {
            driver
        }))
    }

    /// The text of the definition file `relative` (a path under the
    /// workspace's `/work`), read from the shared directory on the host.
    /// That directory is writable from inside the workspace, so the file is
    /// read like the files under `.git` are: no symbolic link is followed on
    /// the way, only a regular file with one name is read, and never more
    /// than a definition can be.
    pub(super) fn read_definition(
        &self,
        repo_host: &str,
        relative: &str,
    ) -> Result<Vec<u8>, ApiError> {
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

    /// Run `action` on the target of the workspace `env` names that `asked`
    /// names (contract N4; see [`Supervisor::addressed`]).
    pub(super) fn with_target<T>(
        &self,
        env: Option<&str>,
        asked: Option<&str>,
        session: &str,
        kind: &str,
        action: impl FnOnce(&Target<'_>, &super::WorkspaceRecord) -> Result<T, ApiError>,
    ) -> Result<T, ApiError> {
        let (name, which) = self.addressed(env, session, asked)?;
        self.refuse_on_peer(&name, &which, kind)?;
        let (record, access) = self.ready_access(&name)?;
        // Keeps the workspace from being stopped or replaced underneath.
        let _reservation = self.reserve_shared(&name, kind)?;
        let _call = self.begin_target_call(&name)?;
        let driver = self.target_driver(&name, &which, &access)?;
        let target = Target {
            name: &name,
            store: self.roster(&name)?.store(&which),
            driver: driver.as_ref(),
        };
        action(&target, &record)
    }

    /// The store of target `target` of workspace `name`.
    fn store_of(&self, name: &str, target: &str) -> Result<TargetStore, ApiError> {
        Ok(self.roster(name)?.store(target))
    }

    /// `target.up` (contract N4, N5): a new target from a definition, or the
    /// stopped one started again; either must fit beside the targets that
    /// run, and its networks are made first.
    ///
    /// A definition that asks for a card that reaches out is not started
    /// this way: see [`target_up_as`](Self::target_up_as).
    pub fn target_up(
        &self,
        params: &TargetUpParams,
        session: &str,
    ) -> Result<TargetUpResult, ApiError> {
        match self.target_up_as(params, session, UpAs::Unasked)? {
            UpOutcome::Started(result) => Ok(result),
            _ => Err(ApiError::internal("target.up answered without starting")),
        }
    }

    /// Whether `target.up` with these parameters names a definition that
    /// asks for a card that reaches out. A look and nothing more: what
    /// cannot be read is for the call itself to report.
    pub(crate) fn target_up_mentions_outbound(
        &self,
        params: &TargetUpParams,
        session: &str,
    ) -> bool {
        let look = || -> Option<bool> {
            let name = self
                .resolve_for_operation(params.env.as_deref(), session)
                .ok()?;
            let text = match &params.file {
                Some(file) => {
                    let record = self.record(&name)?;
                    self.read_definition(&record.repo.host, file).ok()?
                }
                None => {
                    let roster = self.roster(&name).ok()?;
                    let which = roster
                        .resolve(params.name.as_deref())
                        .ok()?
                        .unwrap_or_else(|| DEFAULT_TARGET_NAME.to_string());
                    roster.store(&which).definition().ok()?
                }
            };
            Some(self.definition_for_here(&text).ok()?.wants_outbound())
        };
        look().unwrap_or(false)
    }

    /// `target.up`, with what the user has said about a card that reaches
    /// out.
    pub(crate) fn target_up_as(
        &self,
        params: &TargetUpParams,
        session: &str,
        how: UpAs<'_>,
    ) -> Result<UpOutcome, ApiError> {
        let name = self.resolve_for_operation(params.env.as_deref(), session)?;
        let (record, access) = self.ready_access(&name)?;
        let _reservation = self.reserve_shared(&name, "target.up")?;
        let _call = self.begin_target_call(&name)?;
        let roster = self.roster(&name)?;
        let which = match (&params.file, params.name.as_deref()) {
            (Some(_), asked) => {
                let which = asked.unwrap_or(DEFAULT_TARGET_NAME);
                if !is_env_name(which) {
                    return Err(ApiError::invalid(format!(
                        "`{which}` is not a valid target name: lowercase letters, digits and `-`, starting with a letter, at most 32 characters"
                    )));
                }
                which.to_string()
            }
            (None, asked) => roster
                .resolve(asked)?
                .unwrap_or_else(|| DEFAULT_TARGET_NAME.to_string()),
        };
        // Which driver: the one of the target that is there, whatever the
        // new definition says (it is asked whether that one still runs);
        // otherwise the new definition's (design 0025).
        let text = match &params.file {
            Some(file) => Some(self.read_definition(&record.repo.host, file)?),
            None => None,
        };
        self.refuse_on_suspended_target(&name, &which, "target.up")?;
        let existing = roster.store(&which).load().ok().flatten();
        let written = text
            .as_ref()
            .and_then(|text| self.definition_for_here(text).ok());
        let peer = match (&existing, &written) {
            (Some(record), _) => record.is_peer(),
            (None, Some(definition)) => definition.is_peer(),
            (None, None) => false,
        };
        let mut wants_outbound = false;
        let mut digest = String::new();
        let driver: Arc<dyn TargetDriver> = if peer {
            let repo = (!record.repo.host.is_empty()).then(|| PathBuf::from(&record.repo.host));
            // A new one gets the network its definition says (MP contract
            // item 10); one started again gets the definition it has on
            // disk.
            let stored = roster.store(&which).definition().ok();
            let stored_definition = stored.as_ref().and_then(|text| parse_definition(text).ok());
            let starts = written.as_ref().or(stored_definition.as_ref());
            let network_port = starts.and_then(peer_network_port);
            wants_outbound = starts.is_some_and(TargetDefinition::wants_outbound);
            let sound = starts.is_some_and(TargetDefinition::wants_sound);
            if (wants_outbound || sound) && !self.peer_host().has_the_devices_of_0029() {
                let field = if wants_outbound { "outbound" } else { "sound" };
                return Err(super::peers::not_on_this_host(field));
            }
            digest = definition_digest(text.as_deref().or(stored.as_deref()).unwrap_or_default());
            let grant = match &how {
                UpAs::Allowed { grant, .. } if wants_outbound => Some(grant.clone()),
                _ => None,
            };
            self.peer_driver_with(&name, &which, &access, network_port, repo, (grant, sound))
        } else {
            self.target_driver(&name, &which, &access)?
        };
        let target = Target {
            name: &name,
            store: roster.store(&which),
            driver: driver.as_ref(),
        };
        // What design 0008 §8.6 answers first is answered before the other
        // targets and the networks are looked at: a list that cannot be
        // read must not hide a definition that is wrong.
        let definition = match &text {
            Some(text) => {
                self.definition_for_here(text)?;
                Some(target.before_placing(text, record.memory_mb)?)
            }
            None => None,
        };
        // A peer target takes room in the host's budget, not the
        // workspace's (MP contract item 6).
        let _room = match (&definition, &existing) {
            (Some(definition), _) if definition.is_peer() => {
                Some(self.peer_room(&name, &which, definition.memory_mb(), true, &roster)?)
            }
            (None, Some(existing)) if existing.is_peer() => {
                Some(self.peer_room(&name, &which, existing.memory_mb, false, &roster)?)
            }
            _ => None,
        };
        // One that runs is answered (busy) by the call itself: nothing is
        // started, and nobody is asked.
        let starts_reaching_out = wants_outbound
            && !existing.as_ref().is_some_and(|record| {
                self.peer_driver(&name, &which, None)
                    .is_running(&record.instance)
            });
        match how {
            UpAs::Unasked if starts_reaching_out => return Err(outbound_needs_a_yes()),
            UpAs::Checking if starts_reaching_out => {
                return Ok(UpOutcome::ToAsk {
                    env: name,
                    target: which,
                    definition: digest,
                });
            }
            UpAs::Checking => return Ok(UpOutcome::NothingToAsk),
            UpAs::Allowed {
                definition: Some(approved),
                ..
            } if approved != digest => return Err(definition_changed()),
            UpAs::Unasked | UpAs::Allowed { .. } => {}
        }
        let networks = roster.networks().map_err(|error| {
            ApiError::internal(format!(
                "the networks of workspace `{name}` cannot be read: {error}"
            ))
        })?;
        let beside = self.beside(&name, &roster, &access, &which)?;
        // A name that is taken is answered by `up_placed` (busy), and a
        // record the driver no longer knows is cleared there; either way the
        // number it had is the one to use. Only a new name takes a number.
        let next = || roster.slot_for_new();
        let placement = Placement {
            hosting_memory_mb: record.memory_mb,
            place: &in_workspace,
            slot: match target.store.load().ok().flatten() {
                Some(existing) => SlotChoice::Known(existing.slot),
                None => SlotChoice::Next(&next),
            },
            networks: &networks,
            beside,
            clocks: Vec::new(),
        };
        let result = match &text {
            Some(text) => target.up_placed(text, &placement, MadeBy::Agent)?,
            None => target.up_again_placed(Some(MadeBy::Agent), &placement)?,
        };
        self.adopt_networks(&roster, &target.store);
        Ok(UpOutcome::Started(result))
    }

    /// `target.list` (contract N8): every target in the workspace, with
    /// the state the driver reports while the workspace is ready. A stopped
    /// workspace answers from its records.
    pub fn target_list(
        &self,
        params: &TargetListParams,
        session: &str,
    ) -> Result<TargetListResult, ApiError> {
        let name = self.resolve_for_operation(params.env.as_deref(), session)?;
        let roster = self.roster(&name)?;
        let records = roster.records().map_err(|error| {
            ApiError::internal(format!(
                "the targets of workspace `{name}` cannot be listed: {error}"
            ))
        })?;
        let ready = self.ready_access(&name).ok();
        let mut targets = Vec::new();
        for (target, record) in records {
            // A record that cannot be read is no target (M2's rule): skip
            // it rather than hide every other target behind one bad file.
            let Some(record) = record else {
                continue;
            };
            let mut state = record.state;
            if state == TargetState::Running && self.is_suspended(&name) {
                state = TargetState::Paused;
            }
            if let Some((_, access)) = &ready {
                if let Ok(driver) = self.target_driver(&name, &target, access) {
                    match driver.status(&record.instance) {
                        Ok(StatusReport::Present(status)) => {
                            state = if status.paused {
                                TargetState::Paused
                            } else if status.running {
                                TargetState::Running
                            } else {
                                TargetState::Stopped
                            };
                        }
                        Ok(StatusReport::Absent) => state = TargetState::Stopped,
                        Err(_) => {}
                    }
                }
            }
            targets.push(TargetSummary {
                suspended: record.is_peer() && self.peer_suspended(&name, &target),
                name: target,
                state,
                memory_mb: record.memory_mb,
                display: record.display,
                pointer: record.pointer,
                networks: record.nics.iter().map(|nic| nic.net.clone()).collect(),
                made_by: match record.made_by {
                    crate::target::store::MadeBy::Agent => sysemble_api::MadeBy::Agent,
                    crate::target::store::MadeBy::Check => sysemble_api::MadeBy::Check,
                },
            });
        }
        targets.sort_by(|left, right| left.name.cmp(&right.name));
        Ok(TargetListResult { targets })
    }

    /// `target.link` (contract N6, N8).
    pub fn target_link(
        &self,
        params: &TargetLinkParams,
        session: &str,
    ) -> Result<TargetLinkResult, ApiError> {
        let action = params.action().map_err(ApiError::invalid)?;
        let change = match action {
            LinkAction::Set => {
                let conditions = params.conditions();
                if let Some(problem) = conditions.problems("link").into_iter().next() {
                    return Err(ApiError::invalid(problem));
                }
                LinkChange::Set(conditions)
            }
            LinkAction::Clear => LinkChange::Clear,
            LinkAction::Unplug => LinkChange::Unplug,
            LinkAction::Plug => LinkChange::Plug,
        };
        self.with_target(
            params.env.as_deref(),
            params.name.as_deref(),
            session,
            "target.link",
            |target, _| {
                let changed = target.link_change(&params.net, &change)?;
                Ok(TargetLinkResult {
                    interface: changed.interface,
                })
            },
        )
    }

    /// `target.fault` (contract N7, N8).
    pub fn target_fault(
        &self,
        params: &TargetFaultParams,
        session: &str,
    ) -> Result<TargetFaultResult, ApiError> {
        let timeout = params.timeout.unwrap_or(BALLOON_DEFAULT_TIMEOUT_S);
        if !(1..=MAX_TIMEOUT_S).contains(&timeout) {
            return Err(ApiError::invalid(format!(
                "timeout must be between 1 and {MAX_TIMEOUT_S} seconds"
            )));
        }
        let disk = params.disk_error.is_some();
        let memory = params.memory_mb.is_some();
        let clock = params.clock_to.is_some() || params.clock_by_s.is_some();
        let memory_clear = params.clear && !disk && !memory && !clock;
        let kinds = usize::from(disk) + usize::from(memory || memory_clear) + usize::from(clock);
        let combos = "use one of: --disk-error <序号> [--clear]; --memory-mb <MiB> [--timeout <秒>]; --clear [--timeout <秒>] (memory); --clock-to <时间>; --clock-by <秒>";
        let invalid = || ApiError::invalid(format!("invalid fault combination; {combos}"));
        if kinds != 1 {
            return Err(invalid());
        }
        if params.clear && memory {
            return Err(invalid());
        }
        if params.timeout.is_some() && (disk || clock) {
            return Err(invalid());
        }
        if params.clock_to.is_some() && params.clock_by_s.is_some() {
            return Err(invalid());
        }
        if params.clear && clock {
            return Err(invalid());
        }
        if memory || memory_clear {
            let (memory_mb, request) = self.with_target(
                params.env.as_deref(),
                params.name.as_deref(),
                session,
                "target.fault",
                |target, _| {
                    let memory_mb = target
                        .store
                        .load()
                        .map_err(|error| ApiError::internal(error.to_string()))?
                        .map(|record| record.memory_mb)
                        .unwrap_or(0);
                    let request = if memory_clear {
                        memory_mb
                    } else {
                        params.memory_mb.unwrap_or(0)
                    };
                    if !(128..=memory_mb).contains(&request) {
                        return Err(ApiError::invalid(format!(
                            "{request} MiB is not between 128 and the target's {memory_mb} MiB"
                        )));
                    }
                    target.balloon(Some(request))?;
                    Ok((memory_mb, request))
                },
            )?;
            let deadline = std::time::Instant::now() + Duration::from_secs(timeout);
            loop {
                // Each reading is a short call of its own: the target-call
                // lock is not held while waiting.
                let actual = self.with_target(
                    params.env.as_deref(),
                    params.name.as_deref(),
                    session,
                    "target.fault",
                    |target, _| target.balloon(None),
                )?;
                let reached = if memory_clear {
                    actual + BALLOON_TOLERANCE_MB >= memory_mb
                } else {
                    actual <= request + BALLOON_TOLERANCE_MB
                };
                if reached {
                    break;
                }
                if std::time::Instant::now() >= deadline {
                    return Err(ApiError::new(
                        ErrorCode::SysembleTimeout,
                        format!(
                            "the balloon did not reach {request} MiB within {timeout}s; it is at {actual} MiB"
                        ),
                    ));
                }
                std::thread::sleep(Duration::from_secs(1));
            }
            return self.with_target(
                params.env.as_deref(),
                params.name.as_deref(),
                session,
                "target.fault",
                |target, _| {
                    let status = target.status()?;
                    Ok(TargetFaultResult {
                        disk_errors: status.disk_errors,
                        balloon: status.balloon,
                        clock_offset_ms: status.clock_offset_ms.unwrap_or(0),
                    })
                },
            );
        }
        self.with_target(
            params.env.as_deref(),
            params.name.as_deref(),
            session,
            "target.fault",
            |target, _| {
                if let Some(disk) = params.disk_error {
                    target.disk_error(disk, !params.clear)?;
                } else if let Some(to) = &params.clock_to {
                    target.clock_change(&ClockChange::To(to.clone()))?;
                } else if let Some(by) = params.clock_by_s {
                    target.clock_change(&ClockChange::By(by))?;
                }
                let status = target.status()?;
                Ok(TargetFaultResult {
                    disk_errors: status.disk_errors,
                    balloon: status.balloon,
                    clock_offset_ms: status.clock_offset_ms.unwrap_or(0),
                })
            },
        )
    }

    pub fn target_status(
        &self,
        params: &TargetQueryParams,
        session: &str,
    ) -> Result<TargetStatusResult, ApiError> {
        let name = self.resolve_for_operation(params.env.as_deref(), session)?;
        let stopped = self
            .record(&name)
            .is_some_and(|record| record.state == "stopped");
        if stopped {
            // A stopped workspace cannot be asked: answer from what the host
            // kept, and say so.
            let roster = self.roster(&name)?;
            let which = roster
                .resolve(params.name.as_deref())?
                .unwrap_or_else(|| DEFAULT_TARGET_NAME.to_string());
            let store = roster.store(&which);
            let record = store.load().map_err(|error| {
                ApiError::internal(format!(
                    "the record of target `{which}` in workspace `{name}` cannot be read: {error}"
                ))
            })?;
            let Some(record) = record else {
                return Err(crate::target::service::no_target_error(&name, &store));
            };
            let mut status = crate::target::service::status_from_record(&name, &record);
            status.suspend = self.target_suspend_status(&name, &which);
            if self.is_suspended(&name) && record.state == TargetState::Running {
                // In the workspace's memory, and to go on with it.
                status.state = TargetState::Paused;
            }
            return Ok(status);
        }
        self.with_target(
            params.env.as_deref(),
            params.name.as_deref(),
            session,
            "target.status",
            |target, _| {
                let mut status = target.status()?;
                status.forwards = self
                    .forwards
                    .into_machine(&WindowKey::target(target.name, target.store.target_name()));
                status.suspend =
                    self.target_suspend_status(target.name, target.store.target_name());
                Ok(status)
            },
        )
    }

    pub fn target_down(
        &self,
        params: &TargetDownParams,
        session: &str,
    ) -> Result<TargetDownResult, ApiError> {
        self.with_target(
            params.env.as_deref(),
            params.name.as_deref(),
            session,
            "target.down",
            |target, _| {
                // A target that is named and has no record: whatever its
                // state directory holds is cleared as M2 L5 does, and the
                // answer is the one N8 gives for a name that is not there.
                let named_and_absent =
                    params.name.is_some() && matches!(target.store.load(), Ok(None));
                // The window goes with the machine, closed or not.
                let which = target.store.target_name();
                self.close_windows_to_stop(target.name, Some(which));
                self.close_forwards(target.name, Some(which), ForwardEnd::Stop);
                self.drop_kept_memory(target.name, Some(which), Dropped::Stop)?;
                let result = target.down(params.keep)?;
                self.windows.reset(&WindowKey::target(target.name, which));
                if named_and_absent {
                    return Err(target.no_target());
                }
                Ok(result)
            },
        )
    }

    pub fn target_serial(
        &self,
        params: &TargetSerialParams,
        session: &str,
    ) -> Result<TargetSerialResult, ApiError> {
        self.with_target(
            params.env.as_deref(),
            params.name.as_deref(),
            session,
            "target.serial",
            |target, _| target.serial(params.since, params.tail),
        )
    }

    pub fn target_ui(
        &self,
        params: &TargetQueryParams,
        session: &str,
    ) -> Result<TargetUiResult, ApiError> {
        let recognizer = self.recognizer();
        self.with_target(
            params.env.as_deref(),
            params.name.as_deref(),
            session,
            "target.ui",
            |target, _| {
                target.ui(
                    recognizer.as_ref(),
                    &self.reading_of(&Self::reading_key(target)),
                )
            },
        )
    }

    pub fn target_frame(
        &self,
        params: &TargetFrameParams,
        session: &str,
    ) -> Result<TargetFrameResult, ApiError> {
        self.with_target(
            params.env.as_deref(),
            params.name.as_deref(),
            session,
            "target.frame",
            |target, _| target.frame(params.region.as_deref(), params.scale),
        )
    }

    /// End the open fast paths to the screens of workspace `name`'s
    /// targets: all of them, or only `target`'s.
    pub(crate) fn close_displays(&self, name: &str, target: Option<&str>) {
        let prefix = format!("{name}/");
        let closing: Vec<Arc<crate::supervisor::display::DisplayHandle>> = {
            let mut displays = self
                .displays
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let keys: Vec<String> = displays
                .keys()
                .filter(|key| match target {
                    Some(target) => **key == format!("{prefix}{target}"),
                    None => key.starts_with(&prefix),
                })
                .cloned()
                .collect();
            keys.iter().filter_map(|key| displays.remove(key)).collect()
        };
        for handle in closing {
            handle.close();
        }
    }

    /// How many fast paths are open (or waiting for their connection) to
    /// the screens of workspace `name`'s targets.
    pub fn open_displays(&self, name: &str) -> usize {
        let prefix = format!("{name}/");
        let mut displays = self
            .displays
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        displays.retain(|_, handle| !handle.finished());
        displays
            .keys()
            .filter(|key| key.starts_with(&prefix))
            .count()
    }

    /// `target.display` (design 0023 §3): the user's fast path to a
    /// target's screen. Only while the user controls the workspace.
    pub fn target_display(
        &self,
        params: &TargetDisplayParams,
        session: &str,
    ) -> Result<TargetDisplayResult, ApiError> {
        let (name, which) =
            self.addressed(params.env.as_deref(), session, params.name.as_deref())?;
        self.refuse_on_peer(&name, &which, "target.display")?;
        let owner = self.paths(&name).read_ownership().owner();
        if !super::user_controls(owner) {
            return Err(ApiError::invalid(format!(
                "workspace `{name}` is under the agent's control; its target's display is not opened"
            ))
            .with_next("take the workspace over first"));
        }
        let (_record, access) = self.ready_access(&name)?;
        let _reservation = self.reserve_shared(&name, "target.display")?;
        let _call = self.begin_target_call(&name)?;
        let driver = self.target_driver(&name, &which, &access)?;
        let target = Target {
            name: &name,
            store: self.roster(&name)?.store(&which),
            driver: driver.as_ref(),
        };
        // Running, with a screen; and how large that screen is now.
        let frame = target.frame(None, None)?.frame;
        // One at a time for a target: an earlier one ends here.
        self.close_displays(&name, Some(&which));
        let guest_socket = driver.display_socket().ok_or_else(|| {
            ApiError::invalid("this target serves no remote display")
                .with_next("look with target.frame and type with target.input")
        })?;
        let executor = Arc::clone(&self.config.executor);
        let layout = crate::home::HomeLayout::new(&self.config.home);
        let stem = layout.display_socket_stem();
        if let Some(dir) = stem.parent().filter(|dir| *dir != layout.run_dir()) {
            // `run/` is there and private already; the short directory may
            // not be, and is checked like the API socket's.
            crate::exec::ssh::ensure_private_directory(dir).map_err(|error| {
                ApiError::internal(format!("cannot use {}: {error:?}", dir.display()))
            })?;
        }
        let label = format!("{name}/{which}");
        let noted = label.clone();
        let opened = crate::supervisor::display::open(
            &stem,
            Box::new(move || executor.open_socket(&access, &guest_socket)),
            Box::new(move |what| eprintln!("sysemble-runtime: display of {noted}: {what}")),
        )
        .map_err(|error| ApiError::internal(format!("cannot open the display socket: {error}")))?;
        self.displays
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(label, Arc::clone(&opened.handle));
        Ok(TargetDisplayResult {
            socket: opened.socket.to_string_lossy().into_owned(),
            token: opened.token,
            expires_s: sysemble_api::DISPLAY_TOKEN_SECONDS,
            width: frame.width,
            height: frame.height,
        })
    }

    /// `target.input`. Typing a long text takes minutes; the workspace is
    /// held for all of it, and nothing more is sent once the caller is gone.
    pub fn target_input(
        &self,
        params: &TargetInputParams,
        session: &str,
        events: &EventSink,
    ) -> Result<TargetInputResult, ApiError> {
        self.with_target(
            params.env.as_deref(),
            params.name.as_deref(),
            session,
            "target.input",
            |target, _| {
                let to = params.to.unwrap_or(InputSink::Keyboard);
                // Held until the last key is sent, or this fails. The serial
                // port is not something a window types into.
                let _sending = match to {
                    InputSink::Serial => None,
                    InputSink::Keyboard => {
                        self.enter_target_input(target.name, target.store.target_name())?
                    }
                };
                target.input(
                    params.text.as_deref(),
                    &params.keys,
                    &params.pointer,
                    to,
                    &|| !events.is_closed(),
                )
            },
        )
    }

    /// A call into the target (design 0011 §1.5). The workspace stays
    /// reserved from start to end, so it cannot be stopped or replaced
    /// underneath. The one-target-call-at-a-time lock is held only while the
    /// call is prepared, and again briefly to word a failure: the driver call
    /// in between lasts as long as the command does, and status, the screen
    /// and other commands have to be served meanwhile.
    fn reach_target<T>(
        &self,
        env: Option<&str>,
        asked: Option<&str>,
        session: &str,
        kind: &str,
        reaching: Reaching<'_>,
        run: impl FnOnce(&Target<'_>, &Reach) -> Result<T, Outcome>,
    ) -> Result<T, ApiError> {
        self.reach_target_told(env, asked, session, kind, reaching, run)
            .map_err(|(error, _)| error)
    }

    /// [`reach_target`](Self::reach_target), with what a failure was about:
    /// the same error code stands for different things, and a check gives
    /// them different results (contract L9, amendment 9). Only here is it
    /// still known which it was.
    pub(super) fn reach_target_told<T>(
        &self,
        env: Option<&str>,
        asked: Option<&str>,
        session: &str,
        kind: &str,
        reaching: Reaching<'_>,
        run: impl FnOnce(&Target<'_>, &Reach) -> Result<T, Outcome>,
    ) -> Result<T, (ApiError, About)> {
        let plain = |error: ApiError| (error, About::Other);
        let (name, which) = self.addressed(env, session, asked).map_err(plain)?;
        self.refuse_on_peer(&name, &which, kind).map_err(plain)?;
        let (_record, access) = self.ready_access(&name).map_err(plain)?;
        let _reservation = self.reserve_shared(&name, kind).map_err(plain)?;
        let store = self.store_of(&name, &which).map_err(plain)?;
        let (driver, reach) = {
            let _call = self.begin_target_call(&name).map_err(plain)?;
            let driver = self.target_driver(&name, &which, &access).map_err(plain)?;
            let target = Target {
                name: &name,
                store: store.clone(),
                driver: driver.as_ref(),
            };
            let reach = target.reach_prepare().map_err(|outcome| {
                let about = about_of(&outcome, reaching);
                (target.reach_error(outcome, reaching), about)
            })?;
            (driver, reach)
        };
        let target = Target {
            name: &name,
            store,
            driver: driver.as_ref(),
        };
        run(&target, &reach).map_err(|outcome| {
            // Nothing held the target still while the driver was at work, so
            // what a failure means is settled by looking at it again; that
            // writes its record and needs the lock. If the lock cannot be
            // had, the failure is reported as the tool gave it rather than
            // replaced by "busy".
            let outcome = match self.begin_target_call(&name) {
                Ok(_call) => target.reach_settle(&reach, outcome),
                Err(_) => outcome,
            };
            let about = about_of(&outcome, reaching);
            (target.reach_error(outcome, reaching), about)
        })
    }

    /// `target.exec`. A command that returns non-zero is not an error: the
    /// result carries its exit code.
    pub fn target_exec(
        &self,
        params: &TargetExecParams,
        session: &str,
    ) -> Result<TargetExecResult, ApiError> {
        let timeout = Duration::from_secs(params.timeout_s.unwrap_or(REACH_TIMEOUT_S));
        let reaching = Reaching::Exec { timeout };
        let command = match reach::command_line(&params.argv) {
            Ok(command) => command,
            Err(Outcome::Invalid(message)) => return Err(ApiError::invalid(message)),
            Err(other) => return Err(ApiError::internal(format!("{other:?}"))),
        };
        let report = self.reach_target(
            params.env.as_deref(),
            params.name.as_deref(),
            session,
            "target.exec",
            reaching,
            |target, reach| target.reach_exec(reach, &command, timeout),
        )?;
        Ok(TargetExecResult {
            exit_code: report.exit_code,
            stdout: String::from_utf8_lossy(&report.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&report.stderr).into_owned(),
            stdout_dropped_bytes: report.stdout_dropped,
            stderr_dropped_bytes: report.stderr_dropped,
            duration_ms: report.duration_ms,
            channel: AccessChannel::Ssh,
        })
    }

    /// `target.copy`. The workspace's side of the copy is read or written
    /// inside the workspace; the host hands over two paths and gets back a
    /// length and a digest.
    pub fn target_copy(
        &self,
        params: &TargetCopyParams,
        session: &str,
    ) -> Result<TargetCopyResult, ApiError> {
        let timeout = Duration::from_secs(params.timeout_s.unwrap_or(REACH_TIMEOUT_S));
        let invalid = |outcome: Outcome| match outcome {
            Outcome::Invalid(message) => ApiError::invalid(message),
            other => ApiError::internal(format!("{other:?}")),
        };
        let moved = match params.direction().map_err(ApiError::invalid)? {
            CopyDirection::Into { to, src } => {
                reach::target_path("to", to).map_err(invalid)?;
                let work = reach::work_path("src", src).map_err(invalid)?;
                self.reach_target(
                    params.env.as_deref(),
                    params.name.as_deref(),
                    session,
                    "target.copy",
                    Reaching::Into { src, to, timeout },
                    |target, reach| target.reach_put(reach, &work, to, timeout),
                )?
            }
            CopyDirection::OutOf { from, dst } => {
                reach::target_path("from", from).map_err(invalid)?;
                let work = reach::work_path("dst", dst).map_err(invalid)?;
                self.reach_target(
                    params.env.as_deref(),
                    params.name.as_deref(),
                    session,
                    "target.copy",
                    Reaching::OutOf { from, dst, timeout },
                    |target, reach| target.reach_get(reach, from, &work, timeout),
                )?
            }
        };
        Ok(TargetCopyResult {
            bytes: moved.bytes,
            sha256: moved.sha256,
        })
    }

    /// The target's driver and which target is meant, found with the
    /// one-target-call-at-a-time lock held and handed back without it
    /// (design 0012 §3.2). `prepare` decides what "which target" takes.
    fn kept_target(
        &self,
        name: &str,
        which: &str,
        prepare: impl FnOnce(&Target<'_>) -> Result<Instance, ApiError>,
    ) -> Result<(Arc<dyn TargetDriver>, Instance), ApiError> {
        let (_record, access) = self.ready_access(name)?;
        let _call = self.begin_target_call(name)?;
        let driver = self.target_driver(name, which, &access)?;
        let instance = prepare(&Target {
            name,
            store: self.store_of(name, which)?,
            driver: driver.as_ref(),
        })?;
        Ok((driver, instance))
    }

    /// Word a failed driver call of the save-point family. The target is
    /// looked at again for that — which needs the lock; when it cannot be
    /// had, the failure is reported as the tool gave it rather than replaced
    /// by "busy".
    fn kept_failure(
        &self,
        store: TargetStore,
        name: &str,
        driver: &dyn TargetDriver,
        instance: &Instance,
        keeping: Keeping<'_>,
        error: DriverError,
    ) -> ApiError {
        let target = Target {
            name,
            store,
            driver,
        };
        let call = self.begin_target_call(name).ok();
        target.saves_error(error, instance, keeping, call.is_some())
    }

    /// `target.checkpoint` and `target.restore` (design 0012 §3.2). The
    /// workspace stays reserved from start to end; the driver call — a copy
    /// of the target's disks — runs without the target-call lock, so status
    /// and the serial log are served meanwhile.
    fn keep_target<T>(
        &self,
        env: Option<&str>,
        asked: Option<&str>,
        session: &str,
        kind: &str,
        keeping: Keeping<'_>,
        run: impl FnOnce(&Target<'_>, &Instance) -> Result<T, DriverError>,
    ) -> Result<T, ApiError> {
        let (name, which) = self.addressed(env, session, asked)?;
        self.refuse_on_peer(&name, &which, kind)?;
        let _reservation = self.reserve_shared(&name, kind)?;
        let (driver, instance) =
            self.kept_target(&name, &which, |target| target.saves_prepare())?;
        let store = self.store_of(&name, &which)?;
        let target = Target {
            name: &name,
            store: store.clone(),
            driver: driver.as_ref(),
        };
        run(&target, &instance).map_err(|error| {
            self.kept_failure(store, &name, driver.as_ref(), &instance, keeping, error)
        })
    }

    /// `target.checkpoint`.
    pub fn target_checkpoint(
        &self,
        params: &TargetQueryParams,
        session: &str,
    ) -> Result<TargetCheckpointResult, ApiError> {
        self.keep_target(
            params.env.as_deref(),
            params.name.as_deref(),
            session,
            "target.checkpoint",
            Keeping::Checkpoint,
            |target, instance| target.checkpoint(instance),
        )
    }

    /// `target.restore`.
    pub fn target_restore(
        &self,
        params: &TargetRestoreParams,
        session: &str,
    ) -> Result<TargetRestoreResult, ApiError> {
        let id = params.checkpoint.as_str();
        self.keep_target(
            params.env.as_deref(),
            params.name.as_deref(),
            session,
            "target.restore",
            Keeping::Restore { id },
            |target, instance| target.restore(instance, id),
        )
    }

    /// `target.diff` (design 0012 §3.3): answers at once what can be seen at
    /// once — no target, a running target, a save point that is not there —
    /// and hands the comparison to a job.
    pub fn target_diff(
        self: &Arc<Self>,
        params: &TargetDiffParams,
        session: &str,
    ) -> Result<TargetDiffResult, ApiError> {
        if params.to.as_deref() == Some(params.from.as_str()) {
            return Err(ApiError::invalid(format!(
                "`from` and `to` are the same save point (`{}`); leave `to` out to compare with the disks as they are now",
                params.from
            )));
        }
        let (name, which) =
            self.addressed(params.env.as_deref(), session, params.name.as_deref())?;
        self.refuse_on_peer(&name, &which, "target.diff")?;
        {
            let _reservation = self.reserve_shared(&name, "target.diff")?;
            let (from, to) = (params.from.as_str(), params.to.as_deref());
            self.kept_target(&name, &which, |target| target.diff_check(from, to))?;
        }
        let supervisor = Arc::clone(self);
        let (env, from, to) = (name.clone(), params.from.clone(), params.to.clone());
        let job = self
            .jobs
            .spawn_host("target.diff", Some(name), session, move |job| {
                supervisor.run_target_diff(&env, &which, &from, to.as_deref(), &job)
            })?;
        Ok(TargetDiffResult { job })
    }

    /// The job behind `target.diff`. What was checked when the job was made
    /// is checked again by the tool: the target may have been started, or
    /// taken down, since.
    fn run_target_diff(
        &self,
        name: &str,
        which: &str,
        from: &str,
        to: Option<&str>,
        job: &crate::jobs::HostJobContext,
    ) -> Result<serde_json::Value, ApiError> {
        let cancelled =
            || ApiError::new(ErrorCode::SysembleCancelled, "the diff job was cancelled");
        if job.cancelled() {
            return Err(cancelled());
        }
        let started = std::time::Instant::now();
        let _reservation = self.reserve_shared(name, "target.diff")?;
        let (driver, instance) = self.kept_target(name, which, |target| target.saves_prepare())?;
        job.progress("comparing")?;
        let store = self.store_of(name, which)?;
        let target = Target {
            name,
            store: store.clone(),
            driver: driver.as_ref(),
        };
        let keeping = Keeping::Diff { from, to };
        let mut report = target.diff(&instance, from, to).map_err(|error| {
            self.kept_failure(store, name, driver.as_ref(), &instance, keeping, error)
        })?;
        // The tool's call cannot be interrupted from here; a cancellation
        // that came meanwhile takes effect now (design 0012 §3.3).
        if job.cancelled() {
            return Err(cancelled());
        }
        if let Some(timings) = report
            .get_mut("timings_ms")
            .and_then(serde_json::Value::as_object_mut)
        {
            timings.insert(
                "host_total".to_string(),
                serde_json::json!(started.elapsed().as_millis() as u64),
            );
        }
        Ok(report)
    }

    /// `target.wait`. The workspace is held for one round at a time, not for
    /// the whole wait: other `target.*` calls are served in between.
    pub fn target_wait(
        &self,
        params: &TargetWaitParams,
        session: &str,
        events: &EventSink,
    ) -> Result<TargetWaitResult, ApiError> {
        let condition = Condition::from_params(
            params.serial.as_deref(),
            params.text.as_deref(),
            params.stage,
        )?;
        let recognizer = self.recognizer();
        // Which target is settled once, not again every round.
        let (env, which) =
            self.addressed(params.env.as_deref(), session, params.name.as_deref())?;
        let (env, asked) = (Some(env.as_str()), Some(which.as_str()));
        let unless_told = self.with_target(env, asked, session, "target.wait", |target, _| {
            target.wait_begin(&condition)
        })?;
        let limit = params.timeout_s.map_or(unless_told, Duration::from_secs);
        let state = std::cell::RefCell::new(WaitState::default());
        let started = std::time::Instant::now();
        wait_loop(
            condition.interval(),
            limit,
            &mut || {
                self.with_target(env, asked, session, "target.wait", |target, _| {
                    target.wait_round(
                        &condition,
                        recognizer.as_ref(),
                        &self.reading_of(&Self::reading_key(target)),
                        &mut state.borrow_mut(),
                    )
                })
            },
            &mut |waited| {
                self.with_target(env, asked, session, "target.wait", |target, _| {
                    Ok(target.wait_timed_out(
                        &condition,
                        waited,
                        recognizer.as_ref(),
                        &self.reading_of(&Self::reading_key(target)),
                        &mut state.borrow_mut(),
                    ))
                })
                // The time is up whether or not the scene can be had.
                .unwrap_or_else(|error| timed_out_without_scene(&condition, waited, &error))
            },
            &|| !events.is_closed(),
            &|| started.elapsed(),
            &std::thread::sleep,
        )
        .map_err(|end| match end {
            WaitEnd::Failed(error) => error,
            WaitEnd::CallerGone => ApiError::internal("client disconnected"),
        })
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

    #[test]
    fn a_call_waits_for_the_one_before_it_and_gives_up_after_a_while() {
        use std::collections::BTreeSet;
        use std::sync::Mutex;
        let calls = Arc::new(Mutex::new(BTreeSet::new()));
        assert!(claim_within(&calls, "dev", Duration::ZERO));
        // Another workspace is not held up.
        assert!(claim_within(&calls, "other", Duration::ZERO));
        // The same one is: not at once, and not after a while either.
        let started = std::time::Instant::now();
        assert!(!claim_within(&calls, "dev", Duration::ZERO));
        assert!(!claim_within(&calls, "dev", Duration::from_millis(150)));
        assert!(started.elapsed() >= Duration::from_millis(150));
        assert_eq!(calls.lock().unwrap().len(), 2, "a failed claim left a mark");
        // Released in time, the waiting call gets its turn.
        let release = {
            let calls = Arc::clone(&calls);
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(100));
                calls.lock().unwrap().remove("dev");
            })
        };
        let started = std::time::Instant::now();
        assert!(claim_within(&calls, "dev", Duration::from_secs(5)));
        assert!(started.elapsed() < Duration::from_secs(2));
        release.join().unwrap();
    }
}
