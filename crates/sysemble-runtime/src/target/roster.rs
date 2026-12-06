//! The targets of one workspace and its named networks (contract N4, N5;
//! design 0008 §8.1, §8.6): `targets/<workspace>/`.
//!
//! ```text
//! targets/<workspace>/<target>/   one directory per target (see `store`)
//! targets/<workspace>/networks.json
//! ```
//!
//! A target exists when its directory holds a record (`target.json`);
//! nothing else in this directory makes one. Target names and network
//! names keep the workspace-name rule, so they never collide with the file
//! names kept beside them (those carry a dot).
//!
//! M2 kept the one target of a workspace directly in `targets/<workspace>/`.
//! [`Roster::open`] moves such a target to `…/main/` before anything else
//! is read or written there.

use std::fs;
use std::io;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sysemble_api::{
    is_env_name, ApiError, ErrorCode, Ipv4Subnet, DEFAULT_TARGET_NAME, MANAGEMENT_SUBNET,
};

use super::guest::STATE_DIR;
use super::launch::HOST_SSH_PORT;
use super::store::{MadeBy, TargetRecord, TargetStore};
use crate::supervisor::write_json_atomic;

/// Most targets in one workspace (contract N4).
pub const TARGETS_MAX: usize = 8;

/// Most named networks in one workspace (contract N5).
pub const NETWORKS_MAX: usize = 4;

/// The number of a target whose record has none: the one target of M2.
pub const M2_SLOT: u8 = 1;

/// Where an M2 target is gathered while it is moved to `main/`. Starts with
/// a dot, so it is never a target's name.
const MOVING: &str = ".moving-main";

const NETWORKS_FILE: &str = "networks.json";

/// The only version of `networks.json` there is.
pub const NETWORKS_VERSION: u32 = 1;

/// Where the driver keeps the target called `name` in the virtual machine
/// (design 0008 §8.1): `main` where M2 kept its one target, the others
/// beside it.
pub fn state_dir_of(name: &str) -> String {
    if name == DEFAULT_TARGET_NAME {
        STATE_DIR.to_string()
    } else {
        format!("{STATE_DIR}-{name}")
    }
}

/// The forwarded SSH port of the target with number `slot` (1 to 8): 2222
/// for 1, as in M2, and the ports after it.
pub fn ssh_host_port_of(slot: u8) -> u16 {
    HOST_SSH_PORT + u16::from(slot) - 1
}

/// The bridge of network number `id` (design 0008 §8.4).
pub fn bridge_of(id: u8) -> String {
    format!("sxb-{id}")
}

/// The tap of interface `index` (1 to 4, the order of the definition's
/// `networks`) of the target with number `slot`.
pub fn tap_of(slot: u8, index: usize) -> String {
    format!("sxt-{slot}-{index}")
}

/// One named network of a workspace.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetworkEntry {
    pub name: String,
    /// As it was given; parses as an [`Ipv4Subnet`].
    pub subnet: String,
    /// Its number in the virtual machine, 1 to 4: what the driver's names
    /// are made of.
    pub id: u8,
    /// Whether the workspace itself has an address on it (`--attach`).
    pub attach: bool,
    pub made_by: MadeBy,
}

impl NetworkEntry {
    pub fn subnet(&self) -> Option<Ipv4Subnet> {
        Ipv4Subnet::parse(&self.subnet).ok()
    }

    pub fn bridge(&self) -> String {
        bridge_of(self.id)
    }
}

/// `networks.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetworkBook {
    pub version: u32,
    pub networks: Vec<NetworkEntry>,
}

impl Default for NetworkBook {
    fn default() -> Self {
        NetworkBook {
            version: NETWORKS_VERSION,
            networks: Vec::new(),
        }
    }
}

impl NetworkBook {
    pub fn get(&self, name: &str) -> Option<&NetworkEntry> {
        self.networks.iter().find(|entry| entry.name == name)
    }

    pub fn get_mut(&mut self, name: &str) -> Option<&mut NetworkEntry> {
        self.networks.iter_mut().find(|entry| entry.name == name)
    }

    /// The smallest number no network has. `None` when there are already
    /// [`NETWORKS_MAX`].
    pub fn free_id(&self) -> Option<u8> {
        (1..=NETWORKS_MAX as u8).find(|id| self.networks.iter().all(|entry| entry.id != *id))
    }

    /// Why a network `name` on `subnet` cannot be added, as the message of
    /// an invalid-argument answer; `None` when it can. The routes of the
    /// workspace itself (for `--attach`) are checked by the caller, who can
    /// ask the workspace.
    pub fn refusal(&self, name: &str, subnet: &str) -> Option<String> {
        if !is_env_name(name) {
            return Some(format!(
                "`{name}` is not a valid network name: lowercase letters, digits and `-`, starting with a letter, at most 32 characters"
            ));
        }
        if self.get(name).is_some() {
            return Some(format!(
                "this workspace already has a network called `{name}`"
            ));
        }
        let parsed = match Ipv4Subnet::parse(subnet) {
            Ok(parsed) => parsed,
            Err(problem) => return Some(format!("subnet `{subnet}`: {problem}")),
        };
        let management = Ipv4Subnet::parse(MANAGEMENT_SUBNET).expect("the management subnet");
        if parsed.overlaps(management) {
            return Some(format!(
                "subnet `{subnet}` overlaps the management network {MANAGEMENT_SUBNET}"
            ));
        }
        for entry in &self.networks {
            if entry.subnet().is_some_and(|other| other.overlaps(parsed)) {
                return Some(format!(
                    "subnet `{subnet}` overlaps network `{}` ({})",
                    entry.name, entry.subnet
                ));
            }
        }
        None
    }
}

/// The directory of one workspace's targets and networks.
#[derive(Debug, Clone)]
pub struct Roster {
    dir: PathBuf,
    workspace: String,
}

fn ensure(dir: &Path) -> io::Result<()> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
}

fn exists(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

impl Roster {
    /// `targets_root` is `<home>/targets`. Moves an M2 target into `main/`
    /// first (see [`Roster::migrate`]). When that cannot be done, what is
    /// left of it is removed — a record that cannot be read is no target
    /// (design 0008 §8.6, the same end as §5.4 "the host has a record, the
    /// driver has none") — and only a failure to remove is an error.
    pub fn open(targets_root: &Path, workspace: &str) -> io::Result<Roster> {
        let roster = Roster {
            dir: targets_root.join(workspace),
            workspace: workspace.to_string(),
        };
        if roster.migrate().is_err() {
            roster.remove_old_layout()?;
        }
        Ok(roster)
    }

    /// The roster without moving an M2 target first: for code that runs
    /// after [`Roster::open`] has been called for the same workspace.
    pub fn new_unchecked(targets_root: &Path, workspace: &str) -> Roster {
        Roster {
            dir: targets_root.join(workspace),
            workspace: workspace.to_string(),
        }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn workspace(&self) -> &str {
        &self.workspace
    }

    /// Move an M2 target (a record directly in this directory) to `main/`.
    ///
    /// Every entry is moved into a hidden directory first and that is then
    /// renamed to `main`, so a run that stops half-way is finished by the
    /// next: as long as the hidden directory or the old record is there,
    /// everything else here belongs to the M2 target (nothing of the new
    /// layout is written before this has returned).
    pub fn migrate(&self) -> io::Result<()> {
        let moving = self.dir.join(MOVING);
        if !exists(&self.dir.join("target.json")) && !exists(&moving) {
            return Ok(());
        }
        let main = self.dir.join(DEFAULT_TARGET_NAME);
        if exists(&main) && !exists(&moving) {
            // A `main/` beside an M2 record: not something this code ever
            // writes. Leave it to the caller.
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "an M2 target record beside a `main` directory",
            ));
        }
        ensure(&moving)?;
        for entry in fs::read_dir(&self.dir)? {
            let entry = entry?;
            if entry.file_name() == MOVING {
                continue;
            }
            fs::rename(entry.path(), moving.join(entry.file_name()))?;
        }
        fs::rename(&moving, &main)?;
        if let Ok(dir) = fs::File::open(&self.dir) {
            let _ = dir.sync_all();
        }
        Ok(())
    }

    /// Remove an M2 target that could not be moved: everything here.
    fn remove_old_layout(&self) -> io::Result<()> {
        let entries = match fs::read_dir(&self.dir) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error),
        };
        for entry in entries {
            let entry = entry?;
            let path = entry.path();
            let is_dir = entry.file_type().is_ok_and(|kind| kind.is_dir());
            let removed = if is_dir {
                fs::remove_dir_all(&path)
            } else {
                fs::remove_file(&path)
            };
            match removed {
                Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
                _ => {}
            }
        }
        Ok(())
    }

    /// The store of the target called `name`.
    pub fn store(&self, name: &str) -> TargetStore {
        TargetStore::new(&self.dir, name).named(name)
    }

    /// The names of the targets there are (a directory with a record),
    /// sorted.
    pub fn names(&self) -> io::Result<Vec<String>> {
        let entries = match fs::read_dir(&self.dir) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error),
        };
        let mut names = Vec::new();
        for entry in entries {
            let entry = entry?;
            let Some(name) = entry.file_name().to_str().map(str::to_string) else {
                continue;
            };
            if !is_env_name(&name) || !entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                continue;
            }
            if fs::symlink_metadata(entry.path().join("target.json"))
                .is_ok_and(|metadata| metadata.is_file())
            {
                names.push(name);
            }
        }
        names.sort();
        Ok(names)
    }

    /// Every target's record. One that cannot be read is given as `None`
    /// beside its name.
    pub fn records(&self) -> io::Result<Vec<(String, Option<TargetRecord>)>> {
        Ok(self
            .names()?
            .into_iter()
            .map(|name| {
                let record = self.store(&name).load().ok().flatten();
                (name, record)
            })
            .collect())
    }

    fn unreadable(&self, error: io::Error) -> ApiError {
        ApiError::internal(format!(
            "the targets of workspace `{}` cannot be listed: {error}",
            self.workspace
        ))
    }

    /// Which target a `target.*` call means (contract N4). `asked` is the
    /// `name` parameter. Without one: the only target there is; `Ok(None)`
    /// when there is none (each method says what that means); more than one
    /// is an invalid argument that lists them. A name that is given is
    /// checked against the rule and returned whether or not it exists —
    /// the method finds out from the record.
    pub fn resolve(&self, asked: Option<&str>) -> Result<Option<String>, ApiError> {
        if let Some(name) = asked {
            if !is_env_name(name) {
                return Err(ApiError::invalid(format!(
                    "`{name}` is not a valid target name: lowercase letters, digits and `-`, starting with a letter, at most 32 characters"
                )));
            }
            return Ok(Some(name.to_string()));
        }
        let names = self.names().map_err(|error| self.unreadable(error))?;
        match names.as_slice() {
            [] => Ok(None),
            [only] => Ok(Some(only.clone())),
            many => Err(ApiError::invalid(format!(
                "workspace `{}` has {} targets ({}); say which one with --name",
                self.workspace,
                many.len(),
                many.join(", ")
            ))),
        }
    }

    /// The number a new target gets (design 0008 §8.1): the smallest of 1
    /// to 8 that no target here has, stopped ones included. (An M2 target,
    /// moved to `main/`, has 1: its record has no number, and the emulator
    /// it starts again forwards port 2222 as in M2.) `Err` when the
    /// workspace already has [`TARGETS_MAX`] targets.
    pub fn slot_for_new(&self) -> Result<u8, ApiError> {
        let records = self.records().map_err(|error| self.unreadable(error))?;
        if records.len() >= TARGETS_MAX {
            return Err(ApiError::new(
                ErrorCode::SysembleBudgetExceeded,
                format!(
                    "workspace `{}` already has {TARGETS_MAX} targets, the most it can hold ({})",
                    self.workspace,
                    records
                        .iter()
                        .map(|(name, _)| name.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            )
            .with_next(format!(
                "remove one first: sysemble target down {} --name <target>",
                self.workspace
            )));
        }
        // A record that cannot be read still holds a number, and which one
        // nobody can say: a second target must not be started beside it.
        if let Some((broken, _)) = records.iter().find(|(_, record)| record.is_none()) {
            return Err(ApiError::internal(format!(
                "the record of target `{broken}` in workspace `{}` cannot be read",
                self.workspace
            ))
            .with_next(format!(
                "remove what is left of it: sysemble target down {} --name {broken}",
                self.workspace
            )));
        }
        let taken: Vec<u8> = records
            .iter()
            .filter_map(|(_, record)| record.as_ref().map(|record| record.slot))
            .collect();
        Ok((1..=TARGETS_MAX as u8)
            .find(|slot| !taken.contains(slot))
            .expect("fewer than TARGETS_MAX records leave a number free"))
    }

    fn networks_path(&self) -> PathBuf {
        self.dir.join(NETWORKS_FILE)
    }

    /// The workspace's networks; none when the file is not there.
    pub fn networks(&self) -> io::Result<NetworkBook> {
        let text = match fs::read(self.networks_path()) {
            Ok(text) => text,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Ok(NetworkBook::default())
            }
            Err(error) => return Err(error),
        };
        let book: NetworkBook = serde_json::from_slice(&text).map_err(|_| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "networks.json is not a network list",
            )
        })?;
        if book.version != NETWORKS_VERSION {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "networks.json has an unknown version",
            ));
        }
        Ok(book)
    }

    /// Write the workspace's networks (a temporary file first, then renamed
    /// over). An empty list removes the file.
    pub fn save_networks(&self, book: &NetworkBook) -> io::Result<()> {
        if book.networks.is_empty() {
            return match fs::remove_file(self.networks_path()) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
                _ => Ok(()),
            };
        }
        ensure(&self.dir)?;
        write_json_atomic(&self.networks_path(), book)
    }

    /// The names of the targets whose definitions use network `net`, with
    /// the records that say so. A record that cannot be read is counted as
    /// using it: nothing can say it does not.
    pub fn users_of(&self, net: &str) -> io::Result<Vec<String>> {
        Ok(self
            .records()?
            .into_iter()
            .filter(|(_, record)| {
                record
                    .as_ref()
                    .is_none_or(|record| record.nics.iter().any(|nic| nic.net == net))
            })
            .map(|(name, _)| name)
            .collect())
    }

    /// Remove everything: every target's record and the networks.
    pub fn remove(&self) -> io::Result<()> {
        match fs::remove_dir_all(&self.dir) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
#[path = "roster_tests.rs"]
mod tests;
