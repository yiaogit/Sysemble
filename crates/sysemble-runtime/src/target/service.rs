//! What the `target.*` methods do (design 0008 §5.4–§5.6).
//!
//! The caller has already established that the workspace exists, is ready
//! and is not archived, and hands over the store of its target and a driver
//! that reaches into it. From there on:
//!
//! * whether there is a target, and which one, is what the store says;
//! * whether it is running is asked of the driver, every time;
//! * when the driver says the target the store knows is not there, the
//!   store's record is removed and the request is handled as if there had
//!   never been one.

use sha2::{Digest, Sha256};
use sysemble_api::{
    ApiError, Arch, BalloonStatus, DisplayMode, ErrorCode, InterfaceStatus, PausedReason,
    PeerNetworkStatus, PeerTargetStatus, TargetDefinition, TargetDownResult, TargetSerialResult,
    TargetState, TargetStatusResult, TargetUpResult, CLOCK_OFFSET_MAX_S,
};

use super::change::{ClockChange, LinkChange};
use super::driver::NetUp;
use super::driver::{
    DriverError, DriverErrorKind, ExitInfo, PresentStatus, StatusReport, StopReason, TargetDriver,
    Was, SERIAL_READ_DEFAULT,
};
use super::launch::{
    clock_offset_ms, now_ms, translate, Instance, LaunchNic, Seat, LAUNCH_VERSION,
    LAUNCH_VERSION_POINTER,
};
use super::roster::{tap_of, NetworkBook};
use super::store::{
    Applied, EmulatorSeen, MadeBy, NicRecord, SerialCursor, TargetRecord, TargetStore,
    RECORD_VERSION,
};
use super::text::{last_lines, serial_text};
use crate::stages::Families;

/// The smallest size a balloon may be asked for: the least memory a target
/// can have (contract N7.3, M2 L4).
pub const BALLOON_MIN_MB: u64 = 128;

/// A target definition, as the host reads it (for code outside this crate
/// that does not name the interface crate).
pub type Definition = TargetDefinition;

/// A definition file larger than this is not read.
pub const DEFINITION_MAX_BYTES: u64 = 64 * 1024;

/// How many rounds of fetching one request makes at most before it answers
/// with what it has (each round is up to [`SERIAL_READ_DEFAULT`] bytes).
const SERIAL_FETCH_ROUNDS: usize = 80;

/// Read a definition from the text of a `target.yaml`. Every problem is
/// reported, each naming its field.
pub fn parse_definition(text: &[u8]) -> Result<TargetDefinition, ApiError> {
    parse_definition_on(text, None)
}

/// The same for a target that is to be made on a host with the processor
/// `host`, which has to be a peer target's as well. A definition that was
/// taken once is read with [`parse_definition`].
pub fn parse_definition_on(text: &[u8], host: Option<Arch>) -> Result<TargetDefinition, ApiError> {
    if text.len() as u64 > DEFINITION_MAX_BYTES {
        return Err(ApiError::invalid(format!(
            "the target definition is larger than {DEFINITION_MAX_BYTES} bytes"
        )));
    }
    let definition: TargetDefinition = serde_yaml::from_slice(text).map_err(|error| {
        ApiError::invalid(format!(
            "the target definition cannot be read: {}",
            without_values(&error.to_string())
        ))
    })?;
    let problems = definition.problems_on(host);
    if problems.is_empty() {
        Ok(definition.normalized())
    } else {
        Err(ApiError::invalid(format!(
            "the target definition has problems: {}",
            problems.join("; ")
        )))
    }
}

/// A parser's complaint with what it found taken out. The parser quotes the
/// offending text — a value ("invalid type: string \"…\", expected …"), a
/// variant or a field name ("unknown field `…`, expected one of …") — and
/// that text can be a password: written in the wrong place, in the wrong
/// shape, or run together with its key (`{user: dev, password hunter2}`
/// makes the whole of `password hunter2` a field name). Nothing the tool
/// produces may show one (contract L4). What kind of thing was found, what
/// was expected and where (line and column) are kept.
fn without_values(message: &str) -> String {
    // The complaint itself comes before anything it quotes, so of these the
    // one that occurs first is the parser's; a later one is quoted text.
    let first = [
        "invalid type: ",
        "invalid value: ",
        "unknown field ",
        "unknown variant ",
    ]
    .into_iter()
    .filter_map(|prefix| message.find(prefix).map(|start| (start, prefix)))
    .min();
    if let Some((start, prefix)) = first {
        let found = &message[start + prefix.len()..];
        // For the first two the parser names the kind of value before it
        // quotes it ("string \"…\""); for the others what follows is the
        // quoted text itself.
        let kind: String = if prefix.starts_with("invalid") {
            found
                .chars()
                .take_while(|ch| ch.is_ascii_alphabetic())
                .collect()
        } else {
            String::new()
        };
        // The last one: the quoted text may itself contain these words.
        // Where the complaint is ("at line 5 column 8") comes after it.
        let rest = found
            .rfind(", expected ")
            .or_else(|| found.rfind(" at line "))
            .map(|at| &found[at..])
            .unwrap_or("");
        return format!(
            "{}{}{kind}{rest}",
            &message[..start],
            if kind.is_empty() {
                prefix.trim_end()
            } else {
                prefix
            }
        );
    }
    message.to_string()
}

/// The target of one workspace.
pub struct Target<'a> {
    /// The workspace's name, for messages.
    pub name: &'a str,
    pub store: TargetStore,
    pub driver: &'a dyn TargetDriver,
}

/// What changing a link came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkChanged {
    pub interface: InterfaceStatus,
    /// What `tc` showed afterwards, line by line: data only.
    pub qdisc: Vec<String>,
}

/// Another target of the same workspace, as far as starting one needs to
/// know it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Beside {
    pub name: String,
    pub running: bool,
    pub memory_mb: u64,
    pub nics: Vec<NicRecord>,
}

/// The number of a new target: known, or the next free one, asked for only
/// once everything that is reported before "no number left" has passed
/// (design 0008 §8.6).
pub enum SlotChoice<'p> {
    Known(u8),
    Next(&'p dyn Fn() -> Result<u8, ApiError>),
}

/// Where a target starts and what is beside it (contract N4, N5).
pub struct Placement<'p> {
    /// The memory of the virtual machine it runs in.
    pub hosting_memory_mb: u64,
    /// Where a path of the definition is in that machine.
    pub place: &'p dyn Fn(&str) -> String,
    /// For a new target: its number (see `roster`). Not used to start one
    /// again: it has its number.
    pub slot: SlotChoice<'p>,
    /// The named networks there are.
    pub networks: &'p NetworkBook,
    /// Every other target of the workspace, stopped ones included.
    pub beside: Vec<Beside>,
    /// For a new target: its clock moved before it was ever started (the
    /// `clock` steps ahead of a check's first `boot`, contract N9), in
    /// order.
    pub clocks: Vec<ClockChange>,
}

impl<'p> Placement<'p> {
    /// A target alone in its machine, with no networks: what M2 had.
    pub fn alone(hosting_memory_mb: u64, place: &'p dyn Fn(&str) -> String) -> Placement<'p> {
        static NONE: std::sync::OnceLock<NetworkBook> = std::sync::OnceLock::new();
        Placement {
            hosting_memory_mb,
            place,
            slot: SlotChoice::Known(1),
            networks: NONE.get_or_init(NetworkBook::default),
            beside: Vec::new(),
            clocks: Vec::new(),
        }
    }

    /// Whether `memory_mb` more fits beside the targets that run (contract
    /// N4): the sum may not exceed the machine's memory less 512.
    fn room_for(&self, memory_mb: u64) -> Result<(), ApiError> {
        let running: Vec<&Beside> = self.beside.iter().filter(|other| other.running).collect();
        let used: u64 = running.iter().map(|other| other.memory_mb).sum();
        let limit = self
            .hosting_memory_mb
            .saturating_sub(sysemble_api::HOST_MEMORY_RESERVE_MB);
        if used + memory_mb <= limit {
            return Ok(());
        }
        Err(ApiError::new(
            ErrorCode::SysembleBudgetExceeded,
            format!(
                "{memory_mb} MiB more does not fit: the targets running here use {used} MiB ({}), and targets may use {limit} MiB of this machine's {} MiB",
                running
                    .iter()
                    .map(|other| format!("{} {} MiB", other.name, other.memory_mb))
                    .collect::<Vec<_>>()
                    .join(", "),
                self.hosting_memory_mb
            ),
        )
        .with_next("stop one of them first, or give this target less memory"))
    }
}

/// Each interface on a named network, as `target.status` reports it
/// (design 0008 §8.6): network and MAC from the record, the cable from the
/// driver, the conditions as the host last set them in this boot.
fn interfaces_of(record: &TargetRecord, status: &PresentStatus) -> Vec<InterfaceStatus> {
    record
        .nics
        .iter()
        .enumerate()
        .map(|(index, nic)| {
            let seen = status
                .links
                .iter()
                .find(|link| usize::from(link.nic) == index + 1);
            InterfaceStatus {
                net: nic.net.clone(),
                mac: nic.mac.clone(),
                unplugged: status.running && seen.is_some_and(|link| link.unplugged),
                conditions: (status.running && record.applied.boot == record.boot)
                    .then(|| record.applied.conditions.get(&nic.net).cloned())
                    .flatten(),
            }
        })
        .collect()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The answer for the driver errors that mean the same for every method.
pub(crate) fn common(error: DriverError) -> ApiError {
    match error.kind {
        DriverErrorKind::Busy => ApiError::new(
            ErrorCode::SysembleBusy,
            "the target is busy with another operation",
        )
        .with_next("retry in a moment"),
        DriverErrorKind::Timeout => ApiError::new(ErrorCode::SysembleTimeout, error.message),
        DriverErrorKind::Unreachable => {
            ApiError::new(ErrorCode::SysembleGuestUnreachable, error.message)
        }
        DriverErrorKind::Malformed => ApiError::internal(error.message),
        // Everything else reaching this point is a combination the two sides
        // should not produce (design 0008 §5.5).
        kind => ApiError::internal(format!(
            "the target driver failed ({kind:?}): {}",
            error.message
        )),
    }
}

/// The answer for a workspace that has no such target.
pub(crate) fn no_target_error(workspace: &str, store: &TargetStore) -> ApiError {
    let named = store.name_option();
    ApiError::new(
        ErrorCode::SysembleNotFound,
        if named.is_empty() {
            format!("workspace `{workspace}` has no target")
        } else {
            format!(
                "workspace `{workspace}` has no target called `{}`",
                store.target_name()
            )
        },
    )
    .with_next(format!(
        "start one: sysemble target up {workspace}{named} --file target.yaml"
    ))
}

/// What `target.status` says from the record alone while the workspace is
/// stopped: what the record holds is given, what would have to be asked of
/// the target is empty, and the answer says why.
pub(crate) fn status_from_record(workspace: &str, record: &TargetRecord) -> TargetStatusResult {
    TargetStatusResult {
        state: TargetState::Stopped,
        exit_code: record.exit_code,
        stopped_at: record.stopped_at.clone(),
        started_at: record.started_at.clone(),
        stages: Vec::new(),
        display_mode: if !record.display {
            DisplayMode::None
        } else {
            record
                .last_frame
                .as_ref()
                .map(|frame| frame.mode)
                .unwrap_or(DisplayMode::Graphics)
        },
        last_frame_at: None,
        access: None,
        checkpoints: Vec::new(),
        paused_reason: None,
        interfaces: record
            .nics
            .iter()
            .map(|nic| InterfaceStatus {
                net: nic.net.clone(),
                mac: nic.mac.clone(),
                unplugged: false,
                conditions: None,
            })
            .collect(),
        disk_errors: Vec::new(),
        balloon: None,
        clock_offset_ms: (record.launch_version >= 2 && record.clock_offset_ms != 0)
            .then_some(record.clock_offset_ms),
        backend: record.backend(),
        peer: None,
        // MV contract 2.2 item 8: a stopped workspace is not asked.
        window: record.is_peer().then(super::peer::no_window_open),
        forwards: Vec::new(),
        suspend: None,
        warnings: vec![crate::i18n::fill(
            "工位停着，这是记录里最后的状态（`{name}`）",
            &[("name", &workspace)],
        )],
    }
}

impl Target<'_> {
    pub(crate) fn no_target(&self) -> ApiError {
        no_target_error(self.name, &self.store)
    }

    fn busy_with_one(&self, state: &str) -> ApiError {
        if state == "stopped" {
            let named = self.store.name_option();
            let env = self.name;
            let name = self.store.target_name();
            let message = if named.is_empty() {
                crate::i18n::fill(
                    "工位 `{env}` 里已经有一台停着的被测机：要原样再启动，用不带 `file` 的 `target up`；要按新定义换掉，先 `target down`。",
                    &[("env", &env)],
                )
            } else {
                crate::i18n::fill(
                    "工位 `{env}` 里已经有一台停着的被测机 `{name}`：要原样再启动，用不带 `file` 的 `target up`；要按新定义换掉，先 `target down`。",
                    &[("env", &env), ("name", &name)],
                )
            };
            let next = if named.is_empty() {
                crate::i18n::fill(
                    "原样再启动：sysemble target up {env}（不带 `file`）；按新定义换掉：先 sysemble target down {env}，再 sysemble target up {env} --file target.yaml",
                    &[("env", &env)],
                )
            } else {
                crate::i18n::fill(
                    "原样再启动：sysemble target up {env} --name {name}（不带 `file`）；按新定义换掉：先 sysemble target down {env} --name {name}，再 sysemble target up {env} --name {name} --file target.yaml",
                    &[("env", &env), ("name", &name)],
                )
            };
            return ApiError::new(ErrorCode::SysembleBusy, message).with_next(next);
        }
        let named = self.store.name_option();
        ApiError::new(
            ErrorCode::SysembleBusy,
            if named.is_empty() {
                format!(
                    "workspace `{}` already has a target ({state}); a workspace holds one at a time",
                    self.name
                )
            } else {
                format!(
                    "workspace `{}` already has a target called `{}` ({state})",
                    self.name,
                    self.store.target_name()
                )
            },
        )
        .with_next(format!(
            "stop and remove it first: sysemble target down {}{named}",
            self.name
        ))
    }

    pub(super) fn record(&self) -> Result<Option<TargetRecord>, ApiError> {
        self.store.load().map_err(|error| {
            ApiError::internal(format!(
                "the record of the target of `{}` cannot be read: {error}",
                self.name
            ))
            .with_next(format!(
                "remove what is left of it: sysemble target down {}",
                self.name
            ))
        })
    }

    pub(super) fn save(&self, record: &TargetRecord) -> Result<(), ApiError> {
        self.store.save(record).map_err(|error| {
            ApiError::internal(format!(
                "the record of the target cannot be written: {error}"
            ))
        })
    }

    pub(super) fn forget(&self) {
        let _ = self.store.remove();
    }

    /// The record together with what the driver says right now. `None` when
    /// there is no target — also when the record named one the driver no
    /// longer has, in which case the record is gone afterwards.
    pub(super) fn present(&self) -> Result<Option<(TargetRecord, PresentStatus)>, ApiError> {
        let Some(mut record) = self.record()? else {
            return Ok(None);
        };
        match self.driver.status(&record.instance).map_err(common)? {
            StatusReport::Absent => {
                self.forget();
                Ok(None)
            }
            StatusReport::Present(status) => {
                self.note(&mut record, &status);
                self.save(&record)?;
                Ok(Some((record, status)))
            }
        }
    }

    /// Bring the record up to what the driver reported.
    fn note(&self, record: &mut TargetRecord, status: &PresentStatus) {
        if status.boot != record.boot {
            // Started again without the host: a new boot, a new serial log.
            record.begin_boot(status.boot);
            // The frames kept on the host were of the boot before.
            let _ = self.frames().clear();
            self.store.keep_only_serial_of(status.boot);
        }
        record.started_at = status.started_at.clone();
        record.state = match (status.running, status.paused) {
            (true, true) => TargetState::Paused,
            (true, false) => TargetState::Running,
            (false, _) => TargetState::Stopped,
        };
        if !status.running {
            // Its interfaces and balloon went with the emulator.
            record.applied = Applied {
                boot: record.boot,
                ..Applied::default()
            };
        }
        record.exit_code = status.exit.and_then(|exit| exit.code);
        record.ended_by = status.exit.map(|exit| exit.by.into());
        record.stopped_at = status.stopped_at.clone();
    }

    fn start_failed(&self, error: &DriverError) -> ApiError {
        let mut message = format!("the emulator did not start: {}", error.message);
        if !error.stderr_tail.is_empty() {
            message.push_str(&format!(
                "\n--- last {} line(s) of the emulator's standard error ---\n{}",
                error.stderr_tail.len(),
                error.stderr_tail.join("\n")
            ));
        }
        ApiError::new(ErrorCode::SysembleTargetExited, message).with_next(format!(
            "fix what the emulator complains about, then: sysemble target up {} --file target.yaml",
            self.name
        ))
    }

    fn up_result(record: &TargetRecord, created: bool) -> TargetUpResult {
        TargetUpResult {
            created,
            arch: record.arch,
            memory_mb: record.memory_mb,
            display: record.display,
            access: record.access,
            backend: record.backend(),
            disk_copied_bytes: None,
        }
    }

    /// `target.up --file`: create a new target from the definition in `text`.
    /// `hosting_memory_mb` is the memory of the virtual machine it will run
    /// in; `place` maps a path of the definition to where the file is there.
    pub fn up_new(
        &self,
        text: &[u8],
        hosting_memory_mb: u64,
        place: &dyn Fn(&str) -> String,
    ) -> Result<TargetUpResult, ApiError> {
        self.up_new_for(text, hosting_memory_mb, place, MadeBy::Agent)
    }

    /// [`up_new`](Self::up_new), saying whose target it will be.
    pub fn up_new_for(
        &self,
        text: &[u8],
        hosting_memory_mb: u64,
        place: &dyn Fn(&str) -> String,
        made_by: MadeBy,
    ) -> Result<TargetUpResult, ApiError> {
        self.up_placed(text, &Placement::alone(hosting_memory_mb, place), made_by)
    }

    /// The interfaces a new target with number `slot` gets on the named
    /// networks its definition joins (design 0008 §8.2, §8.4).
    fn interfaces(
        &self,
        definition: &TargetDefinition,
        placement: &Placement<'_>,
        slot: u8,
    ) -> Result<Vec<LaunchNic>, ApiError> {
        let mut nics = Vec::new();
        for (index, nic) in definition.networks.iter().enumerate() {
            let Some(entry) = placement.networks.get(&nic.name) else {
                return Err(ApiError::new(
                    ErrorCode::SysembleNotFound,
                    format!(
                        "the definition joins network `{}`, which workspace `{}` does not have",
                        nic.name, self.name
                    ),
                )
                .with_next(format!(
                    "make it first: sysemble net create {} {} --subnet <CIDR>",
                    self.name, nic.name
                )));
            };
            let mac = definition
                .mac_on(self.store.target_name(), &nic.name)
                .unwrap_or_default();
            // Two interfaces with one MAC on one network (contract N4).
            for other in &placement.beside {
                if other
                    .nics
                    .iter()
                    .any(|theirs| theirs.net == nic.name && theirs.mac.eq_ignore_ascii_case(&mac))
                {
                    return Err(ApiError::invalid(format!(
                        "networks: the interface on `{}` would have MAC {mac}, which target `{}` already has there; write another one in the definition",
                        nic.name, other.name
                    )));
                }
            }
            nics.push(LaunchNic {
                net: nic.name.clone(),
                tap: tap_of(slot, index + 1),
                bridge: entry.bridge(),
                mac,
            });
        }
        Ok(nics)
    }

    /// Make every named network that `nets` names exist in the hosting
    /// machine before a target is started on it (contract N5 "rebuilding";
    /// design 0008 §8.4: a restarted workspace has lost them all).
    fn networks_up<'n>(
        &self,
        nets: impl IntoIterator<Item = &'n str>,
        networks: &NetworkBook,
    ) -> Result<(), ApiError> {
        let mut done: Vec<&str> = Vec::new();
        for net in nets {
            if done.contains(&net) {
                continue;
            }
            done.push(net);
            let Some(entry) = networks.get(net) else {
                return Err(ApiError::new(
                    ErrorCode::SysembleNotFound,
                    format!(
                        "the target is on network `{net}`, which workspace `{}` no longer has",
                        self.name
                    ),
                ));
            };
            let Some(subnet) = entry.subnet() else {
                return Err(ApiError::internal(format!(
                    "the record of network `{net}` has a subnet that is not one"
                )));
            };
            self.driver
                .net_up(&NetUp {
                    id: entry.id,
                    subnet,
                    attach: entry.attach,
                })
                .map_err(|error| match error.kind {
                    DriverErrorKind::Invalid => ApiError::invalid(format!(
                        "network `{net}` cannot be made in the workspace: {}",
                        error.message
                    )),
                    _ => common(error),
                })?;
        }
        Ok(())
    }

    /// Create a new target from the definition in `text`, where `placement`
    /// says (contract N4, N5).
    /// The answers a new target gets before the targets beside it and the
    /// networks are looked at, in the order of design 0008 §8.6: the
    /// definition, its memory against the hosting machine's, the name
    /// taken. The definition, read.
    pub(crate) fn before_placing(
        &self,
        text: &[u8],
        hosting_memory_mb: u64,
    ) -> Result<TargetDefinition, ApiError> {
        let definition = parse_definition(text)?;
        if definition.is_workspace() {
            return Err(crate::supervisor::only_for_a_verdict());
        }
        if let Some(problem) = definition.memory_problem(hosting_memory_mb) {
            return Err(ApiError::invalid(problem));
        }
        if let Some((_, status)) = self.present()? {
            return Err(self.busy_with_one(if status.running { "running" } else { "stopped" }));
        }
        Ok(definition)
    }

    pub fn up_placed(
        &self,
        text: &[u8],
        placement: &Placement<'_>,
        made_by: MadeBy,
    ) -> Result<TargetUpResult, ApiError> {
        let definition = self.before_placing(text, placement.hosting_memory_mb)?;
        // A peer target is not in the workspace: it takes none of its
        // memory (the host's budget is checked before this), and its image
        // is taken from the shared directory by the path written.
        let peer = definition.is_peer();
        if !peer {
            placement.room_for(definition.memory_mb())?;
        }
        let slot = match &placement.slot {
            SlotChoice::Known(slot) => *slot,
            SlotChoice::Next(next) => next()?,
        };
        let nics = self.interfaces(&definition, placement, slot)?;
        self.networks_up(nics.iter().map(|nic| nic.net.as_str()), placement.networks)?;
        // Nothing of an earlier target may be mixed into the new one.
        self.forget();
        let instance = Instance::generate();
        let now = now_ms();
        let from_definition = clock_offset_ms(&definition, now);
        let clock_offset_ms = placement
            .clocks
            .iter()
            .try_fold(from_definition, |offset, change| {
                change.applied_to(offset, now)
            })
            .ok_or_else(|| {
                ApiError::invalid("the clock is to be moved to a time that is not one")
            })?;
        let seat = Seat {
            slot,
            nics,
            clock_offset_ms,
        };
        let as_written = |path: &str| path.to_string();
        let place: &dyn Fn(&str) -> String = if peer { &as_written } else { placement.place };
        let launch = translate(&definition, &instance, place, &seat);
        let report = self.driver.up(&launch).map_err(|error| match error.kind {
            DriverErrorKind::Invalid => ApiError::invalid(error.message),
            DriverErrorKind::NotFound => ApiError::new(ErrorCode::SysembleNotFound, error.message),
            DriverErrorKind::Running => self.busy_with_one("running"),
            DriverErrorKind::StartFailed => self.start_failed(&error),
            _ => common(error),
        })?;
        let record = TargetRecord {
            version: RECORD_VERSION,
            instance: instance.clone(),
            definition_sha256: hex(&Sha256::digest(text)),
            arch: definition.written_arch(),
            memory_mb: definition.memory_mb(),
            display: definition.display(),
            pointer: definition.pointer(),
            access: definition.channel(),
            boot: report.boot,
            started_at: report.started_at,
            state: TargetState::Running,
            exit_code: None,
            ended_by: None,
            stopped_at: None,
            serial: SerialCursor {
                boot: report.boot,
                ..SerialCursor::default()
            },
            stages: Vec::new(),
            families: Families::default(),
            boot_timeout_s: definition.boot_timeout_s(),
            last_frame: None,
            made_by,
            emulator: Some(EmulatorSeen {
                version: report.emulator.version,
                machine: report.emulator.machine,
                accel: report.emulator.accel,
                argv: report.emulator.argv,
            }),
            launch_version: if definition.pointer() {
                LAUNCH_VERSION_POINTER
            } else {
                LAUNCH_VERSION
            },
            slot: seat.slot,
            nics: seat
                .nics
                .iter()
                .map(|nic| NicRecord {
                    net: nic.net.clone(),
                    mac: nic.mac.clone(),
                    tap: nic.tap.clone(),
                })
                .collect(),
            clock_offset_ms: seat.clock_offset_ms,
            applied: Applied {
                boot: report.boot,
                ..Applied::default()
            },
            backend: definition.backend,
        };
        let saved = self
            .store
            .save_definition(text)
            .and_then(|()| self.store.save(&record));
        if let Err(error) = saved {
            // A target nobody has a record of could never be stopped by name.
            let stopped = self.driver.down(&instance, false, StopReason::Down);
            self.forget();
            return Err(match stopped {
                Ok(_) => ApiError::internal(format!(
                    "the target was started but its record could not be written, so it was stopped again: {error}"
                )),
                // Say so: it may still be running, and `target down` — which
                // clears whatever the workspace holds — is the way out.
                Err(down_error) => ApiError::internal(format!(
                    "the target was started but its record could not be written ({error}), and stopping it again failed too ({}); it may still be running in the workspace",
                    down_error.message
                ))
                .with_next(format!(
                    "remove it: sysemble target down {}{}",
                    self.name,
                    self.store.name_option()
                )),
            });
        }
        Ok(TargetUpResult {
            disk_copied_bytes: report.disk_copied_bytes,
            ..Self::up_result(&record, true)
        })
    }

    /// `target.up` without `--file`: start the stopped target again on the
    /// disks it has.
    ///
    /// An agent that starts a target again has taken it up: one a self-test
    /// left behind is the agent's from then on.
    pub fn up_again(&self) -> Result<TargetUpResult, ApiError> {
        self.up_again_for(Some(MadeBy::Agent))
    }

    /// [`up_again`](Self::up_again); `takes` says whose the target becomes
    /// when it starts, `None` leaving it whose it was (a self-test's own
    /// `boot` step).
    pub fn up_again_for(&self, takes: Option<MadeBy>) -> Result<TargetUpResult, ApiError> {
        self.up_again_placed(takes, &Placement::alone(u64::MAX, &|path| path.to_string()))
    }

    /// [`up_again_for`](Self::up_again_for), with the other targets and the
    /// networks of the workspace: it must fit beside the ones running, and
    /// its networks are made again first when the workspace has lost them.
    pub fn up_again_placed(
        &self,
        takes: Option<MadeBy>,
        placement: &Placement<'_>,
    ) -> Result<TargetUpResult, ApiError> {
        let Some((mut record, status)) = self.present()? else {
            return Err(self.no_target());
        };
        if status.running {
            return Err(self.busy_with_one("running"));
        }
        if !record.is_peer() {
            placement.room_for(record.memory_mb)?;
        }
        self.networks_up(
            record.nics.iter().map(|nic| nic.net.as_str()),
            placement.networks,
        )?;
        let report = self.driver.resume(&record.instance).map_err(|error| match error.kind {
            DriverErrorKind::NotFound => {
                self.forget();
                self.no_target()
            }
            DriverErrorKind::Running => self.busy_with_one("running"),
            DriverErrorKind::StartFailed => self.start_failed(&error),
            DriverErrorKind::Invalid => ApiError::invalid(format!(
                "the stopped target cannot be started again: {}",
                error.message
            ))
            .with_next(format!(
                "remove it and start a new one: sysemble target down {0}{1}; sysemble target up {0}{1} --file target.yaml",
                self.name,
                self.store.name_option()
            )),
            _ => common(error),
        })?;
        record.begin_boot(report.boot);
        record.started_at = report.started_at;
        record.state = TargetState::Running;
        record.exit_code = None;
        record.ended_by = None;
        record.stopped_at = None;
        if let Some(made_by) = takes {
            record.made_by = made_by;
        }
        // The frames kept on the host were of the boot before.
        let _ = self.frames().clear();
        self.store.keep_only_serial_of(report.boot);
        self.save(&record)?;
        Ok(Self::up_result(&record, false))
    }

    /// Whether the frame the record remembers is too old to tell the mode
    /// of the screen by. The frame's time is the workspace's clock; one
    /// that cannot be compared with the host's counts as old.
    fn last_look_is_old(&self, record: &TargetRecord) -> bool {
        const FRESH_MS: i64 = 5_000;
        let Some(taken) = record
            .last_frame
            .as_ref()
            .and_then(|frame| crate::oplog::parse_timestamp(&frame.taken_at))
        else {
            return true;
        };
        let Some(now) = crate::oplog::parse_timestamp(&crate::oplog::now_timestamp()) else {
            return true;
        };
        !(0..=FRESH_MS).contains(&(now - taken))
    }

    /// Whose the target is (design 0013 §1.3); `None` when there is none.
    pub fn made_by(&self) -> Result<Option<MadeBy>, ApiError> {
        Ok(self.present()?.map(|(record, _)| record.made_by))
    }

    /// `target.status`.
    pub fn status(&self) -> Result<TargetStatusResult, ApiError> {
        let Some((mut record, mut status)) = self.present()? else {
            return Err(self.no_target());
        };
        // The stages are told from what the target has said: bring that up
        // to date first (design 0010 §7). When it cannot be had this once,
        // what is recorded stands.
        match self.fetch_serial(&mut record) {
            Ok(()) => self.save(&record)?,
            Err(error) if error.code == ErrorCode::SysembleNotFound => return Err(error),
            Err(_) => {}
        }
        // The mode is judged on a frame. One that is older than a few
        // seconds (or none yet) says little about the screen now, so the
        // screen is looked at; when no picture can be had, what is recorded
        // stands.
        if record.display && status.running && self.last_look_is_old(&record) {
            let gone_or_stopped = matches!(
                self.try_look(&mut record),
                Err(error) if matches!(
                    error.code,
                    ErrorCode::SysembleNotFound | ErrorCode::SysembleTargetExited
                )
            );
            if gone_or_stopped {
                // It stopped, or went, between the two questions. What was
                // learnt a moment ago is no longer so: ask again and answer
                // from that, never "running" from before.
                let Some(now) = self.present()? else {
                    return Err(self.no_target());
                };
                (record, status) = now;
            }
        }
        let window = status
            .window
            .as_deref()
            .filter(|_| record.is_peer())
            .cloned();
        Ok(TargetStatusResult {
            state: record.state,
            exit_code: record.exit_code,
            stopped_at: record.stopped_at.clone(),
            started_at: record.started_at.clone(),
            stages: record.stages.clone(),
            // Without a display there is no mode; otherwise the mode judged
            // on the last frame, and "graphics" while none has been taken.
            display_mode: if !record.display {
                DisplayMode::None
            } else {
                record
                    .last_frame
                    .as_ref()
                    .map(|frame| frame.mode)
                    .unwrap_or(DisplayMode::Graphics)
            },
            last_frame_at: record
                .last_frame
                .as_ref()
                .map(|frame| frame.taken_at.clone()),
            access: record.access,
            checkpoints: status.saves.clone(),
            paused_reason: status.paused.then_some(PausedReason::IoError),
            interfaces: interfaces_of(&record, &status),
            disk_errors: if status.running {
                status.disk_errors.clone()
            } else {
                Vec::new()
            },
            balloon: (status.running && record.applied.boot == record.boot)
                .then_some(record.applied.balloon_target_mb)
                .flatten()
                .map(|target_mb| BalloonStatus {
                    target_mb,
                    actual_mb: status.balloon_mb.unwrap_or(target_mb),
                }),
            clock_offset_ms: (record.launch_version >= 2 && record.clock_offset_ms != 0)
                .then_some(record.clock_offset_ms),
            backend: record.backend(),
            peer: record.is_peer().then(|| {
                self.driver
                    .peer_status(&record.instance)
                    .unwrap_or_else(|| PeerTargetStatus {
                        helper_running: false,
                        serial_seen: false,
                        hint: None,
                        network: PeerNetworkStatus::none(),
                        outbound: false,
                        sound: false,
                    })
            }),
            warnings: window
                .iter()
                .filter(|window| !window.known)
                .map(|_| crate::i18n::tr("窗口状态未确认").to_string())
                .collect(),
            window,
            forwards: Vec::new(),
            // Known to the supervisor, which adds it.
            suspend: None,
        })
    }

    fn not_running(&self) -> ApiError {
        ApiError::new(
            ErrorCode::SysembleTargetExited,
            format!(
                "the target{} of `{}` is not running",
                self.store.name_option().replace(" --name", ""),
                self.name
            ),
        )
        .with_next(format!(
            "start it: sysemble target up {}{}",
            self.name,
            self.store.name_option()
        ))
    }

    /// What a driver call on a target that should run says when it fails.
    fn on_a_running_one(&self, error: DriverError) -> ApiError {
        match error.kind {
            DriverErrorKind::NotRunning => self.not_running(),
            DriverErrorKind::NotFound => {
                self.forget();
                self.no_target()
            }
            DriverErrorKind::Invalid => ApiError::invalid(error.message),
            _ => common(error),
        }
    }

    /// The record and status of a target that has to be running for what
    /// comes next.
    fn running_one(&self) -> Result<(TargetRecord, PresentStatus), ApiError> {
        let Some((record, status)) = self.present()? else {
            return Err(self.no_target());
        };
        if !status.running {
            return Err(self.not_running());
        }
        Ok((record, status))
    }

    /// Change the interface on network `net` (contract N6; `target.link`
    /// and the check executor): conditions set or cleared, the cable out or
    /// in. Returns the interface as it is now, and what `tc` read back.
    pub fn link_change(&self, net: &str, change: &LinkChange) -> Result<LinkChanged, ApiError> {
        let Some((mut record, status)) = self.present()? else {
            return Err(self.no_target());
        };
        let Some(index) = record.nics.iter().position(|nic| nic.net == net) else {
            return Err(ApiError::invalid(format!(
                "target `{}` of `{}` is not on network `{net}`",
                self.store.target_name(),
                self.name
            )));
        };
        if let LinkChange::Set(conditions) = change {
            if conditions.is_empty() {
                return Err(ApiError::invalid(
                    "give at least one of delay, jitter and loss (or clear the conditions)",
                ));
            }
            if let Some(problem) = conditions.problems("link").into_iter().next() {
                return Err(ApiError::invalid(problem));
            }
        }
        if !status.running {
            return Err(self.not_running());
        }
        let report = self
            .driver
            .link(&record.instance, index as u8 + 1, change)
            .map_err(|error| self.on_a_running_one(error))?;
        if record.applied.boot != record.boot {
            record.applied = Applied {
                boot: record.boot,
                ..Applied::default()
            };
        }
        match change {
            LinkChange::Set(conditions) => {
                record
                    .applied
                    .conditions
                    .insert(net.to_string(), conditions.clone());
            }
            LinkChange::Clear => {
                record.applied.conditions.remove(net);
            }
            LinkChange::Unplug | LinkChange::Plug => {}
        }
        self.save(&record)?;
        Ok(LinkChanged {
            interface: InterfaceStatus {
                net: net.to_string(),
                mac: record.nics[index].mac.clone(),
                unplugged: report.unplugged,
                conditions: record.applied.conditions.get(net).cloned(),
            },
            qdisc: report.qdisc,
        })
    }

    /// Make writes to disk `disk` fail, or not (contract N7.2). Returns the
    /// disks writes to which fail now.
    pub fn disk_error(&self, disk: u32, on: bool) -> Result<Vec<u32>, ApiError> {
        let (record, _) = self.running_one()?;
        let writable = self
            .store
            .definition()
            .ok()
            .and_then(|text| parse_definition(&text).ok())
            .is_some_and(|definition| definition.disk_is_writable(disk));
        if !writable {
            return Err(ApiError::invalid(format!(
                "disk {disk} is not a writable disk of this target (0 is the main disk when it is a disk, k the k-th blank disk)"
            )));
        }
        if record.launch_version < 2 {
            return Err(ApiError::invalid(
                "this target was created by an earlier version, whose disks cannot be made to fail; create it again",
            ));
        }
        self.driver
            .disk_error(&record.instance, disk, on)
            .map_err(|error| self.on_a_running_one(error))?;
        match self.driver.status(&record.instance).map_err(common)? {
            StatusReport::Present(status) => Ok(status.disk_errors),
            StatusReport::Absent => Err(self.no_target()),
        }
    }

    /// Ask the balloon for `mb` MiB, or with `None` only read it (contract
    /// N7.3). Returns its actual size; does not wait for it.
    pub fn balloon(&self, mb: Option<u64>) -> Result<u64, ApiError> {
        let (mut record, _) = self.running_one()?;
        if record.launch_version < 2 {
            return Err(ApiError::invalid(
                "this target was created by an earlier version and has no balloon; create it again",
            ));
        }
        if let Some(mb) = mb {
            if !(BALLOON_MIN_MB..=record.memory_mb).contains(&mb) {
                return Err(ApiError::invalid(format!(
                    "{mb} MiB is not between {} and the target's {} MiB",
                    BALLOON_MIN_MB, record.memory_mb
                )));
            }
        }
        let actual = self
            .driver
            .balloon(&record.instance, mb)
            .map_err(|error| self.on_a_running_one(error))?;
        if let Some(mb) = mb {
            if record.applied.boot != record.boot {
                record.applied = Applied {
                    boot: record.boot,
                    ..Applied::default()
                };
            }
            record.applied.balloon_target_mb = Some(mb);
            self.save(&record)?;
        }
        Ok(actual)
    }

    /// Move the hardware clock of the stopped target (contract N7.4).
    /// Returns the offset it will start with.
    pub fn clock_change(&self, change: &ClockChange) -> Result<i64, ApiError> {
        let Some((mut record, status)) = self.present()? else {
            return Err(self.no_target());
        };
        if status.running {
            return Err(ApiError::new(
                ErrorCode::SysembleBusy,
                "the clock of a running target cannot be moved; it takes effect at the next start",
            )
            .with_next(format!(
                "stop it first, keeping it: sysemble target down {}{} --keep",
                self.name,
                self.store.name_option()
            )));
        }
        if record.launch_version < 2 {
            return Err(ApiError::invalid(
                "this target was created by an earlier version, whose clock cannot be moved; create it again",
            ));
        }
        let offset = change
            .applied_to(record.clock_offset_ms, now_ms())
            .filter(|offset| offset.unsigned_abs() <= CLOCK_OFFSET_MAX_S as u64 * 1000)
            .ok_or_else(|| {
                ApiError::invalid(
                    "the clock would be more than 100 years from real time, or the time is not one",
                )
            })?;
        self.driver
            .clock(&record.instance, offset)
            .map_err(|error| match error.kind {
                DriverErrorKind::Running => ApiError::new(
                    ErrorCode::SysembleBusy,
                    "the target was started meanwhile; its clock cannot be moved now",
                ),
                _ => self.on_a_running_one(error),
            })?;
        record.clock_offset_ms = offset;
        self.save(&record)?;
        Ok(offset)
    }

    /// `target.down`: stop the target — the same as cutting its power — and,
    /// unless `keep`, remove everything about it. No target is not an error.
    pub fn down(&self, keep: bool) -> Result<TargetDownResult, ApiError> {
        let nothing = TargetDownResult {
            was: None,
            kept: false,
        };
        let record = match self.store.load() {
            Ok(record) => record,
            // A record nobody can read: with --keep there is nothing sensible
            // to keep; without it, everything goes, which is what was asked.
            Err(error) if keep => {
                return Err(ApiError::internal(format!(
                    "the record of the target of `{}` cannot be read: {error}",
                    self.name
                ))
                .with_next(format!("remove it: sysemble target down {}", self.name)))
            }
            Err(_) => None,
        };
        let Some(mut record) = record else {
            // Clear a state directory nobody claims (the workspace's disk can
            // bring an old one back, and a start whose record could not be
            // written can leave one running). With --keep as well: without a
            // record there is nothing the host could keep or ever start again.
            self.driver
                .down(&Instance::generate(), false, StopReason::Down)
                .map_err(common)?;
            self.forget();
            return Ok(nothing);
        };
        let report = self
            .driver
            .down(&record.instance, keep, StopReason::Down)
            .map_err(common)?;
        let was = match report.was {
            Was::Running => Some(TargetState::Running),
            Was::Stopped => Some(TargetState::Stopped),
            Was::Absent => None,
        };
        if !keep || was.is_none() {
            self.forget();
            return Ok(TargetDownResult { was, kept: false });
        }
        record.state = TargetState::Stopped;
        record.exit_code = report.exit.and_then(|exit: ExitInfo| exit.code);
        record.ended_by = report.exit.map(|exit: ExitInfo| exit.by.into());
        self.save(&record)?;
        Ok(TargetDownResult { was, kept: true })
    }

    /// Fetch whatever serial output the driver has that the host does not,
    /// and try what came against the boot-stage rules (design 0010 §4).
    ///
    /// When fetching fails part of the way, what the earlier rounds brought
    /// is on disk already; the record that says how far is written here, so
    /// that the next fetch does not bring the same bytes a second time. (A
    /// caller whose fetch succeeded writes the record itself.)
    pub(super) fn fetch_serial(&self, record: &mut TargetRecord) -> Result<(), ApiError> {
        let before = record.serial;
        let fetched = self.fetch_serial_bytes(record);
        self.note_serial(record);
        if fetched.is_err() && record.serial != before && self.store.dir().exists() {
            let _ = self.store.save(record);
        }
        fetched
    }

    /// Bring the serial output of the current boot to the host, all of it,
    /// and say which boot that is, how many bytes of it the driver has
    /// handed over, and whether some were past what is kept. `None` when
    /// there is no target. For whoever keeps the log (a
    /// sealed verdict does): a restart discards the log of the boot before.
    pub fn serial_to_the_end(&self) -> Result<Option<SerialCursor>, ApiError> {
        let Some(mut record) = self.record()? else {
            return Ok(None);
        };
        // One fetch brings a bounded number of pieces; go on while it still
        // brings something.
        loop {
            let before = record.serial;
            let fetched = self.fetch_serial(&mut record);
            match fetched {
                Ok(()) if record.serial == before => break,
                Ok(()) => {}
                Err(error) if error.code == ErrorCode::SysembleNotFound => return Ok(None),
                Err(error) => return Err(error),
            }
        }
        self.save(&record)?;
        Ok(Some(record.serial))
    }

    fn fetch_serial_bytes(&self, record: &mut TargetRecord) -> Result<(), ApiError> {
        for _ in 0..SERIAL_FETCH_ROUNDS {
            if record.serial.boot != record.boot {
                record.serial = SerialCursor {
                    boot: record.boot,
                    ..SerialCursor::default()
                };
            }
            let chunk = self
                .driver
                .serial(&record.instance, record.serial.fetched, SERIAL_READ_DEFAULT)
                .map_err(|error| match error.kind {
                    DriverErrorKind::NotFound => {
                        self.forget();
                        self.no_target()
                    }
                    _ => common(error),
                })?;
            if chunk.boot != record.boot {
                // Started again since the last look: begin its log anew.
                record.begin_boot(chunk.boot);
                // The frames kept on the host were of the boot before.
                let _ = self.frames().clear();
                self.store.keep_only_serial_of(chunk.boot);
                continue;
            }
            // The file never holds more than the record knows of. It can,
            // after bytes were appended and the record was not written (a
            // failure in between, or the process ending): those bytes are
            // about to be fetched again, so they go first.
            if !record.serial.truncated {
                self.store
                    .trim_serial(record.boot, record.serial.fetched)
                    .map_err(|error| {
                        ApiError::internal(format!("serial output could not be stored: {error}"))
                    })?;
            }
            let kept_all = self
                .store
                .append_serial(record.boot, &chunk.bytes)
                .map_err(|error| {
                    ApiError::internal(format!("serial output could not be stored: {error}"))
                })?;
            record.serial.truncated |= !kept_all;
            record.serial.fetched = chunk.next;
            if chunk.next >= chunk.size {
                break;
            }
        }
        Ok(())
    }

    /// `target.serial`: the serial log of the current boot as text, from
    /// `since` (a byte offset of the raw log) on; with `tail`, only the last
    /// that many lines.
    pub fn serial(
        &self,
        since: Option<u64>,
        tail: Option<u32>,
    ) -> Result<TargetSerialResult, ApiError> {
        let Some(mut record) = self.record()? else {
            return Err(self.no_target());
        };
        let fetched = self.fetch_serial(&mut record);
        if fetched.is_ok() || self.store.dir().exists() {
            // Keep what was fetched even when a later round failed.
            let _ = self.store.save(&record);
        }
        fetched?;
        let offset = record.serial.fetched;
        let since = since.unwrap_or(0);
        let raw = if since >= offset {
            Vec::new()
        } else {
            self.store
                .read_serial(record.boot, since)
                .map_err(|error| {
                    ApiError::internal(format!("stored serial output cannot be read: {error}"))
                })?
        };
        let text = serial_text(&raw);
        let text = match tail {
            Some(lines) => last_lines(&text, lines as usize).to_string(),
            None => text,
        };
        Ok(TargetSerialResult { text, offset })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::target::fake::FakeTarget;
    use crate::target::launch::in_workspace;
    use std::path::PathBuf;
    use sysemble_api::{AccessChannel, Arch};

    const DEFINITION: &str = "apiVersion: sysemble.dev/target/v1\nimage: out/disk.img\narch: x86_64\naccess:\n  ssh:\n    user: root\n    password: test-only\n";

    struct Bench {
        root: PathBuf,
        driver: FakeTarget,
    }

    impl Bench {
        fn new(tag: &str) -> Bench {
            let root = std::env::temp_dir().join(format!(
                "sysemble-target-service-{tag}-{}-{:?}",
                std::process::id(),
                std::thread::current().id()
            ));
            let _ = std::fs::remove_dir_all(&root);
            Bench {
                root,
                driver: FakeTarget::new(),
            }
        }

        fn target(&self) -> Target<'_> {
            Target {
                name: "dev",
                store: TargetStore::new(&self.root.join("targets"), "dev"),
                driver: &self.driver,
            }
        }

        fn up(&self) -> TargetUpResult {
            self.target()
                .up_new(DEFINITION.as_bytes(), 4096, &in_workspace)
                .unwrap()
        }
    }

    impl Drop for Bench {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    fn code(error: &ApiError) -> ErrorCode {
        error.code
    }

    #[test]
    fn a_definition_is_read_from_yaml_and_every_problem_is_named() {
        let definition = parse_definition(DEFINITION.as_bytes()).unwrap();
        assert_eq!(definition.arch, Some(Arch::X86_64));
        assert_eq!(definition.channel(), Some(AccessChannel::Ssh));
        let error = parse_definition(
            b"apiVersion: sysemble.dev/target/v1\nimage: /abs.img\narch: aarch64\nfirmware: bios\n",
        )
        .unwrap_err();
        assert_eq!(code(&error), ErrorCode::SysembleInvalidArgument);
        assert!(error.message.contains("image:"), "{}", error.message);
        assert!(error.message.contains("firmware:"), "{}", error.message);
        for bad in [
            &b"not: [yaml"[..],
            b"image: x\n",
            b"apiVersion: v\nimage: x\narch: x86_64\nextra: 1\n",
        ] {
            assert_eq!(
                code(&parse_definition(bad).unwrap_err()),
                ErrorCode::SysembleInvalidArgument
            );
        }
        let huge = vec![b'#'; DEFINITION_MAX_BYTES as usize + 1];
        assert_eq!(
            code(&parse_definition(&huge).unwrap_err()),
            ErrorCode::SysembleInvalidArgument
        );
    }

    #[test]
    fn up_status_down_and_what_is_recorded() {
        let bench = Bench::new("lifecycle");
        let target = bench.target();
        assert_eq!(
            code(&target.status().unwrap_err()),
            ErrorCode::SysembleNotFound
        );
        assert_eq!(
            code(&target.up_again().unwrap_err()),
            ErrorCode::SysembleNotFound
        );

        let up = bench.up();
        assert!(up.created);
        assert_eq!(
            (up.arch, up.memory_mb, up.display),
            (Arch::X86_64, 2048, true)
        );
        assert_eq!(up.access, Some(AccessChannel::Ssh));
        assert_eq!(
            bench.driver.launch().unwrap().main.path,
            "/work/out/disk.img"
        );
        // The definition is kept as given; the record does not hold the password.
        assert_eq!(target.store.definition().unwrap(), DEFINITION.as_bytes());
        let record_text = std::fs::read_to_string(target.store.dir().join("target.json")).unwrap();
        assert!(!record_text.contains("test-only"), "{record_text}");

        let status = target.status().unwrap();
        assert_eq!(status.state, TargetState::Running);
        assert_eq!(status.display_mode, DisplayMode::Graphics);
        assert_eq!((status.exit_code, status.stopped_at.clone()), (None, None));
        assert!(status.stages.is_empty() && status.checkpoints.is_empty());

        let kept = target.down(true).unwrap();
        assert_eq!((kept.was, kept.kept), (Some(TargetState::Running), true));
        let status = target.status().unwrap();
        assert_eq!(status.state, TargetState::Stopped);
        assert_eq!(status.exit_code, None, "ended by a signal: no exit code");
        assert!(status.stopped_at.is_some());

        let again = target.up_again().unwrap();
        assert!(!again.created);
        assert_eq!(again.access, Some(AccessChannel::Ssh));
        let gone = target.down(false).unwrap();
        assert_eq!((gone.was, gone.kept), (Some(TargetState::Running), false));
        assert!(
            !target.store.dir().exists(),
            "everything about it is removed"
        );
        assert_eq!(
            code(&target.status().unwrap_err()),
            ErrorCode::SysembleNotFound
        );
        // Stopping what is not there succeeds, with or without --keep.
        for keep in [false, true] {
            let nothing = target.down(keep).unwrap();
            assert_eq!((nothing.was, nothing.kept), (None, false));
        }
    }

    #[test]
    fn status_tells_the_stages_from_what_the_target_has_said_and_a_new_boot_starts_empty() {
        use sysemble_api::{Stage, TextSource};
        let bench = Bench::new("stages");
        let target = bench.target();
        bench.up();
        bench.driver.print_serial(
            b"BdsDxe: starting Boot0001\r\n[    0.000000] Linux version 6.1.0 (x)\r\n[    0.000000] efi: EFI v2.70 by EDK II\r\n",
        );
        let status = target.status().unwrap();
        let told: Vec<(Stage, TextSource, &str, &str)> = status
            .stages
            .iter()
            .map(|reached| {
                (
                    reached.stage,
                    reached.source,
                    reached.rule.as_str(),
                    reached.line.as_str(),
                )
            })
            .collect();
        assert_eq!(
            told,
            [
                (
                    Stage::Firmware,
                    TextSource::Serial,
                    "firmware-uefi-boot-manager",
                    "BdsDxe: starting Boot0001"
                ),
                (
                    Stage::Kernel,
                    TextSource::Serial,
                    "kernel-banner",
                    "[    0.000000] Linux version 6.1.0 (x)"
                ),
            ]
        );
        assert!(status.stages.iter().all(|reached| !reached.at.is_empty()));
        // Asked again with nothing new said: the same, same moments.
        assert_eq!(target.status().unwrap().stages, status.stages);
        // A prompt has no line end; it is noticed all the same, once.
        bench.driver.print_serial(b"\r\nhost login: ");
        assert_eq!(target.status().unwrap().stages.len(), 3);
        assert_eq!(target.status().unwrap().stages.len(), 3);

        // Stopped: what it reached stays on record, and what it said last
        // before stopping still counts.
        target.down(true).unwrap();
        let stopped = target.status().unwrap();
        assert_eq!(stopped.state, TargetState::Stopped);
        assert_eq!(stopped.stages.len(), 3);
        // Started again: a new boot, nothing reached yet.
        target.up_again().unwrap();
        assert!(target.status().unwrap().stages.is_empty());
        bench.driver.print_serial(b"Linux version 6.1.0\r\n");
        let again = target.status().unwrap();
        assert_eq!(again.stages.len(), 1);
        assert_eq!(again.stages[0].stage, Stage::Kernel);
    }

    #[test]
    fn status_answers_from_the_record_when_the_serial_output_cannot_be_had() {
        let bench = Bench::new("stages-busy");
        let target = bench.target();
        bench.up();
        bench.driver.print_serial(b"Linux version 6.1.0\r\n");
        assert_eq!(target.status().unwrap().stages.len(), 1);
        bench.driver.print_serial(b"host login: ");
        bench.driver.fail_next_serial(DriverError::new(
            DriverErrorKind::Timeout,
            "the workspace did not answer",
        ));
        // Not a failure of status: it says what it knew.
        let status = target.status().unwrap();
        assert_eq!(status.state, TargetState::Running);
        assert_eq!(status.stages.len(), 1);
        assert_eq!(target.status().unwrap().stages.len(), 2);
        // The target gone when its log is asked for: there is none.
        bench.driver.fail_next_serial(DriverError::new(
            DriverErrorKind::NotFound,
            "no such target",
        ));
        assert_eq!(
            code(&target.status().unwrap_err()),
            ErrorCode::SysembleNotFound
        );
    }

    #[test]
    fn one_target_at_a_time_running_or_stopped() {
        let bench = Bench::new("one");
        let target = bench.target();
        bench.up();
        for attempt in [
            target
                .up_new(DEFINITION.as_bytes(), 4096, &in_workspace)
                .unwrap_err(),
            target.up_again().unwrap_err(),
        ] {
            assert_eq!(code(&attempt), ErrorCode::SysembleBusy);
            assert!(attempt.next.unwrap().contains("target down dev"));
        }
        target.down(true).unwrap();
        // Stopped is still "has one": a new definition needs `down` first.
        let stopped = target
            .up_new(DEFINITION.as_bytes(), 4096, &in_workspace)
            .unwrap_err();
        assert_eq!(code(&stopped), ErrorCode::SysembleBusy);
        assert!(stopped.message.contains("停着"), "{}", stopped.message);
    }

    #[test]
    fn the_definition_is_checked_before_anything_is_started() {
        let bench = Bench::new("checked");
        let target = bench.target();
        let too_big = target
            .up_new(DEFINITION.as_bytes(), 2048, &in_workspace)
            .unwrap_err();
        assert_eq!(code(&too_big), ErrorCode::SysembleInvalidArgument);
        assert!(too_big.message.contains("memory_mb"), "{}", too_big.message);
        assert_eq!(
            code(
                &target
                    .up_new(b"image: x\n", 4096, &in_workspace)
                    .unwrap_err()
            ),
            ErrorCode::SysembleInvalidArgument
        );
        assert!(
            bench.driver.calls().is_empty(),
            "{:?}",
            bench.driver.calls()
        );
        let missing = DEFINITION.replace("out/disk.img", "out/missing.img");
        assert_eq!(
            code(
                &target
                    .up_new(missing.as_bytes(), 4096, &in_workspace)
                    .unwrap_err()
            ),
            ErrorCode::SysembleNotFound
        );
        assert!(!target.store.dir().join("target.json").exists());
    }

    #[test]
    fn a_failed_start_is_target_exited_and_leaves_no_record() {
        let bench = Bench::new("startfail");
        let target = bench.target();
        let mut failure = DriverError::new(DriverErrorKind::StartFailed, "it exited at once");
        failure.stderr_tail = vec!["qemu: could not bind 127.0.0.1:2222".to_string()];
        bench.driver.fail_next_start(failure.clone());
        let error = target
            .up_new(DEFINITION.as_bytes(), 4096, &in_workspace)
            .unwrap_err();
        assert_eq!(code(&error), ErrorCode::SysembleTargetExited);
        assert!(
            error.message.contains("could not bind"),
            "{}",
            error.message
        );
        assert_eq!(
            code(&target.status().unwrap_err()),
            ErrorCode::SysembleNotFound
        );

        // A failed restart: the target is still there, stopped.
        bench.up();
        target.down(true).unwrap();
        bench.driver.fail_next_start(failure);
        assert_eq!(
            code(&target.up_again().unwrap_err()),
            ErrorCode::SysembleTargetExited
        );
        assert_eq!(target.status().unwrap().state, TargetState::Stopped);
        assert!(target.up_again().is_ok());
    }

    #[test]
    fn a_target_the_driver_no_longer_has_is_forgotten() {
        let bench = Bench::new("vanished");
        let target = bench.target();
        bench.up();
        bench.driver.vanish();
        assert_eq!(
            code(&target.status().unwrap_err()),
            ErrorCode::SysembleNotFound
        );
        assert!(!target.store.dir().exists());
        // With the record gone, a new one can be created, and `down` succeeds.
        bench.up();
        bench.driver.vanish();
        let down = target.down(false).unwrap();
        assert_eq!((down.was, down.kept), (None, false));
        bench.up();
        bench.driver.vanish();
        assert!(bench
            .target()
            .up_new(DEFINITION.as_bytes(), 4096, &in_workspace)
            .is_ok());
        bench.driver.vanish();
        assert_eq!(
            code(&target.serial(None, None).unwrap_err()),
            ErrorCode::SysembleNotFound
        );
    }

    #[test]
    fn what_the_driver_reports_replaces_what_was_remembered() {
        let bench = Bench::new("observed");
        let target = bench.target();
        bench.up();
        bench.driver.exit_by_itself(3);
        let status = target.status().unwrap();
        assert_eq!(
            (status.state, status.exit_code),
            (TargetState::Stopped, Some(3))
        );
        target.up_again().unwrap();
        bench.driver.lose_the_emulator();
        let status = target.status().unwrap();
        assert_eq!(status.state, TargetState::Stopped);
        assert_eq!((status.exit_code, status.stopped_at), (None, None));
    }

    #[test]
    fn serial_is_fetched_kept_and_returned_as_text() {
        let bench = Bench::new("serial");
        let target = bench.target();
        bench.up();
        bench
            .driver
            .print_serial(b"\x1b[0;32m  OK  \x1b[0m Started sshd\r\n");
        let first = target.serial(None, None).unwrap();
        assert_eq!(first.text, "  OK   Started sshd\n");
        assert_eq!(first.offset, 32);
        // Nothing new: empty from the returned offset, and the same offset.
        let none = target.serial(Some(first.offset), None).unwrap();
        assert_eq!((none.text.as_str(), none.offset), ("", 32));
        bench.driver.print_serial(b"debian login: ");
        let more = target.serial(Some(first.offset), None).unwrap();
        assert_eq!((more.text.as_str(), more.offset), ("debian login: ", 46));
        assert_eq!(target.serial(None, Some(1)).unwrap().text, "debian login: ");
        assert_eq!(target.serial(Some(9999), None).unwrap().text, "");
        // Stopped: the log of the last boot is still answered.
        target.down(true).unwrap();
        assert_eq!(target.serial(None, Some(1)).unwrap().text, "debian login: ");
        // A new boot starts a new log.
        target.up_again().unwrap();
        let fresh = target.serial(None, None).unwrap();
        assert_eq!((fresh.text.as_str(), fresh.offset), ("", 0));
        bench.driver.print_serial(b"second boot\n");
        assert_eq!(target.serial(None, None).unwrap().text, "second boot\n");
    }

    #[test]
    fn a_long_log_is_fetched_in_several_rounds() {
        let bench = Bench::new("long");
        let target = bench.target();
        bench.up();
        let line = b"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcde\n";
        let total = SERIAL_READ_DEFAULT as usize * 2 + 640;
        let mut log = Vec::with_capacity(total);
        while log.len() < total {
            log.extend_from_slice(line);
        }
        bench.driver.print_serial(&log);
        let all = target.serial(None, Some(2)).unwrap();
        assert_eq!(all.offset, log.len() as u64);
        assert_eq!(all.text.lines().count(), 2);
        let serial_calls = bench
            .driver
            .calls()
            .iter()
            .filter(|call| *call == "serial")
            .count();
        assert_eq!(serial_calls, 3);
    }

    #[test]
    fn a_fetch_that_fails_part_of_the_way_does_not_bring_the_same_bytes_twice() {
        let bench = Bench::new("partial");
        let target = bench.target();
        bench.up();
        // Three rounds' worth, every line different.
        let mut log = Vec::new();
        let mut number = 0;
        while log.len() < SERIAL_READ_DEFAULT as usize * 2 + 640 {
            log.extend_from_slice(format!("line {number:08}\n").as_bytes());
            number += 1;
        }
        bench.driver.print_serial(&log);
        // The first round arrives, the second fails. Status does not fail
        // for it — and what arrived is on record.
        bench.driver.fail_serial_after(
            1,
            DriverError::new(DriverErrorKind::Timeout, "the workspace did not answer"),
        );
        assert_eq!(target.status().unwrap().state, TargetState::Running);
        let record = target.record().unwrap().unwrap();
        assert_eq!(record.serial.fetched, SERIAL_READ_DEFAULT);
        assert_eq!(target.store.serial_len(record.boot), SERIAL_READ_DEFAULT);
        // The rest comes with the next asking; nothing is there twice.
        let all = target.serial(None, None).unwrap();
        assert_eq!(all.offset, log.len() as u64);
        assert_eq!(all.text.as_bytes(), log.as_slice());

        // Bytes on disk that no record knows of — the process ended between
        // the two writes — are fetched again, not kept beside themselves.
        bench.driver.print_serial(b"one more line\n");
        let mut record = target.record().unwrap().unwrap();
        target.fetch_serial(&mut record).unwrap();
        // (`record` is not saved.)
        assert_eq!(target.store.serial_len(record.boot), log.len() as u64 + 14);
        let all = target.serial(None, Some(2)).unwrap();
        assert_eq!(all.offset, log.len() as u64 + 14);
        assert_eq!(target.store.serial_len(record.boot), all.offset);
        assert!(all.text.ends_with("\none more line\n"), "{:?}", all.text);
        assert_eq!(all.text.matches("one more line").count(), 1);
    }

    #[test]
    fn a_busy_driver_is_busy_and_a_broken_record_can_still_be_removed() {
        let bench = Bench::new("busy");
        let target = bench.target();
        bench.up();
        bench.driver.set_busy(true);
        assert_eq!(
            code(&target.down(false).unwrap_err()),
            ErrorCode::SysembleBusy
        );
        bench.driver.set_busy(false);

        std::fs::write(target.store.dir().join("target.json"), b"{ broken").unwrap();
        let unreadable = target.status().unwrap_err();
        assert_eq!(code(&unreadable), ErrorCode::SysembleInternal);
        assert!(unreadable.next.unwrap().contains("target down dev"));
        assert_eq!(
            code(&target.down(true).unwrap_err()),
            ErrorCode::SysembleInternal
        );
        let cleared = target.down(false).unwrap();
        assert_eq!((cleared.was, cleared.kept), (None, false));
        assert!(!target.store.dir().exists());
        // The driver was told to clear whatever was there, too.
        assert_eq!(bench.driver.launch(), None);
    }

    #[test]
    fn without_a_record_down_clears_what_still_runs_with_keep_as_well() {
        let bench = Bench::new("orphan");
        let target = bench.target();
        bench.up();
        // The host loses its record; the workspace still runs the target.
        std::fs::remove_dir_all(target.store.dir()).unwrap();
        assert!(bench.driver.launch().is_some());
        let down = target.down(true).unwrap();
        assert_eq!((down.was, down.kept), (None, false));
        assert_eq!(bench.driver.launch(), None, "the orphan is still there");
        assert_eq!(bench.driver.calls().last().unwrap(), "down");
    }

    /// A driver that, right after a start, puts a file where the host's
    /// records go — so the start succeeds and its record cannot be written.
    struct RecordsBlocked<'a> {
        inner: &'a FakeTarget,
        records: PathBuf,
    }

    impl TargetDriver for RecordsBlocked<'_> {
        fn up(
            &self,
            launch: &crate::target::LaunchSpec,
        ) -> Result<crate::target::UpReport, DriverError> {
            let report = self.inner.up(launch)?;
            std::fs::create_dir_all(self.records.parent().unwrap()).unwrap();
            std::fs::write(&self.records, b"").unwrap();
            Ok(report)
        }
        fn resume(&self, instance: &Instance) -> Result<crate::target::UpReport, DriverError> {
            self.inner.resume(instance)
        }
        fn status(&self, instance: &Instance) -> Result<StatusReport, DriverError> {
            self.inner.status(instance)
        }
        fn down(
            &self,
            instance: &Instance,
            keep: bool,
            reason: StopReason,
        ) -> Result<crate::target::DownReport, DriverError> {
            self.inner.down(instance, keep, reason)
        }
        fn serial(
            &self,
            instance: &Instance,
            since: u64,
            max_bytes: u64,
        ) -> Result<crate::target::SerialChunk, DriverError> {
            self.inner.serial(instance, since, max_bytes)
        }
        fn frame(&self, instance: &Instance) -> Result<crate::target::Frame, DriverError> {
            self.inner.frame(instance)
        }
        fn textbuf(&self, instance: &Instance) -> Result<crate::target::TextBuffer, DriverError> {
            self.inner.textbuf(instance)
        }
        fn keys(&self, instance: &Instance, keys: &[Vec<String>]) -> Result<u32, DriverError> {
            self.inner.keys(instance, keys)
        }
        fn serial_write(&self, instance: &Instance, bytes: &[u8]) -> Result<u64, DriverError> {
            self.inner.serial_write(instance, bytes)
        }
    }

    #[test]
    fn a_start_that_cannot_be_recorded_is_stopped_again_or_says_that_it_could_not_be() {
        let bench = Bench::new("unrecorded");
        let records = bench.root.join("targets");
        let blocked = RecordsBlocked {
            inner: &bench.driver,
            records: records.clone(),
        };
        let target = Target {
            name: "dev",
            store: TargetStore::new(&records, "dev"),
            driver: &blocked,
        };

        let error = target
            .up_new(DEFINITION.as_bytes(), 4096, &in_workspace)
            .unwrap_err();
        assert_eq!(code(&error), ErrorCode::SysembleInternal);
        assert!(error.message.contains("stopped again"), "{}", error.message);
        assert_eq!(bench.driver.launch(), None);
        std::fs::remove_file(&records).unwrap();

        // The same, and stopping fails too: the answer must not claim it was
        // stopped, and must say how to get rid of it.
        bench
            .driver
            .fail_next_down(DriverError::new(DriverErrorKind::Timeout, "no answer"));
        let error = target
            .up_new(DEFINITION.as_bytes(), 4096, &in_workspace)
            .unwrap_err();
        assert_eq!(code(&error), ErrorCode::SysembleInternal);
        assert!(
            !error.message.contains("stopped again"),
            "{}",
            error.message
        );
        assert!(
            error.message.contains("may still be running"),
            "{}",
            error.message
        );
        assert!(error.next.unwrap().contains("target down dev"));
        assert!(bench.driver.launch().is_some());
        // And that way out works, in either form.
        std::fs::remove_file(&records).unwrap();
        let down = target.down(true).unwrap();
        assert_eq!((down.was, down.kept), (None, false));
        assert_eq!(bench.driver.launch(), None);
    }

    #[test]
    fn without_a_record_down_does_not_claim_what_it_could_not_look_at() {
        // "No target is not an error" is about there being none — not about
        // success when the workspace could not be asked.
        let bench = Bench::new("orphan-unanswered");
        let target = bench.target();
        bench.driver.set_busy(true);
        for keep in [false, true] {
            assert_eq!(
                code(&target.down(keep).unwrap_err()),
                ErrorCode::SysembleBusy
            );
        }
        bench.driver.set_busy(false);
        bench
            .driver
            .fail_next_down(DriverError::new(DriverErrorKind::Unreachable, "no answer"));
        assert_eq!(
            code(&target.down(true).unwrap_err()),
            ErrorCode::SysembleGuestUnreachable
        );
        let down = target.down(true).unwrap();
        assert_eq!((down.was, down.kept), (None, false));
    }

    #[test]
    fn a_target_whose_end_nobody_recorded_can_be_stopped_and_kept() {
        let bench = Bench::new("unrecorded-end");
        let target = bench.target();
        bench.up();
        bench.driver.lose_the_emulator();
        let down = target.down(true).unwrap();
        assert_eq!((down.was, down.kept), (Some(TargetState::Stopped), true));
        let status = target.status().unwrap();
        assert_eq!(
            (status.state, status.exit_code),
            (TargetState::Stopped, None)
        );
        target.up_again().unwrap();
    }

    #[test]
    fn a_password_in_the_wrong_place_or_shape_is_not_repeated() {
        const HEAD: &str =
            "apiVersion: sysemble.dev/target/v1\nimage: out/disk.img\narch: x86_64\n";
        for (what, tail) in [
            ("a number", "access:\n  ssh:\n    user: dev\n    password: 90210777\n"),
            ("a list", "access:\n  ssh:\n    user: dev\n    password: [hunter2-secret]\n"),
            ("a map", "access:\n  ssh:\n    user: dev\n    password: {is: hunter2-secret}\n"),
            ("in place of the channel", "access:\n  ssh: \"dev:hunter2-secret\"\n"),
            ("in place of access", "access: hunter2-secret\n"),
            ("with words the parser uses", "access:\n  ssh: \"hunter2-secret, expected hunter2-secret\"\n"),
            ("next to an unknown field", "access:\n  ssh:\n    user: dev\n    password: hunter2-secret\n    pasword: 1\n"),
            ("next to a key", "access:\n  ssh:\n    user: dev\n    password: hunter2-secret\n    key: keys/id\n"),
            ("with both channels", "access:\n  ssh:\n    user: dev\n    password: hunter2-secret\n  serial:\n    user: root\n    password: hunter2-secret\n"),
            ("with a bad port", "access:\n  ssh:\n    user: dev\n    password: hunter2-secret\n    port: 0\n"),
            ("run together with its key", "access:\n  ssh: {user: dev, password hunter2-secret}\n"),
            ("as a field name", "access:\n  ssh:\n    user: dev\n    hunter2-secret: 1\n"),
            ("where the firmware belongs", "firmware: hunter2-secret\n"),
            ("as the key itself, absolute", "access:\n  ssh:\n    user: dev\n    key: /hunter2-secret\n"),
            ("as the key itself, climbing", "access:\n  ssh:\n    user: dev\n    key: ../hunter2-secret\n"),
            ("as a field name the parser's own words", "access:\n  ssh:\n    user: dev\n    \"invalid type: hunter2-secret\": 1\n"),
            ("as a value quoting the parser's own words", "access:\n  ssh: \"unknown field hunter2-secret\"\n"),
            ("twice", "access:\n  ssh:\n    user: dev\n    password: hunter2-secret\n    password: hunter2-secret\n"),
            ("cut off", "access:\n  ssh: {user: dev, password: \"hunter2-secret\n"),
        ] {
            let text = format!("{HEAD}{tail}");
            let Err(error) = parse_definition(text.as_bytes()) else {
                // A password that is all digits is still a password.
                assert_eq!(what, "a number", "{what}: accepted");
                continue;
            };
            assert_eq!(code(&error), ErrorCode::SysembleInvalidArgument, "{what}");
            for secret in ["hunter2", "90210777"] {
                assert!(
                    !error.message.contains(secret),
                    "{what}: the message repeats the password: {}",
                    error.message
                );
            }
        }
        for (what, text) in [
            (
                "where the architecture belongs",
                "apiVersion: sysemble.dev/target/v1\nimage: out/disk.img\narch: hunter2-secret\n",
            ),
            (
                "where the version belongs",
                "apiVersion: hunter2-secret\nimage: out/disk.img\narch: x86_64\n",
            ),
        ] {
            let error = parse_definition(text.as_bytes()).unwrap_err();
            assert!(
                !error.message.contains("hunter2"),
                "{what}: {}",
                error.message
            );
        }
        // What is kept is still enough to find the mistake.
        let error =
            parse_definition(format!("{HEAD}access: hunter2-secret\n").as_bytes()).unwrap_err();
        assert!(
            error.message.contains("invalid type: string"),
            "{}",
            error.message
        );
        assert!(error.message.contains("expected"), "{}", error.message);
        let error = parse_definition(format!("{HEAD}cpus: many\n").as_bytes()).unwrap_err();
        assert!(
            error.message.contains("invalid type: string"),
            "{}",
            error.message
        );
        assert!(!error.message.contains("many"), "{}", error.message);
    }
}

#[cfg(test)]
#[path = "service_m3_tests.rs"]
mod m3_tests;
