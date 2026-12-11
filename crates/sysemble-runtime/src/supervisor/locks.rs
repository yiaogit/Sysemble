//! Per-workspace mutual exclusion. Different workspaces never block each other.
//!
//! Commands that only execute inside the guest share a workspace (K16
//! supplement, 2026-12-01); operations that change the disk or lifecycle take
//! an exclusive reservation.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use sysemble_api::{ApiError, ErrorCode};

/// Maximum concurrent shared command reservations per workspace.
pub const MAX_SHARED: usize = 8;

#[derive(Default)]
struct BusySet {
    entries: BTreeMap<String, Busy>,
}

#[derive(Default)]
struct Busy {
    /// Exclusive owner kind, if one is held.
    exclusive: Option<String>,
    /// Number of shared command reservations.
    shared: usize,
    /// Kinds of the shared reservations, for BUSY diagnostics.
    shared_kinds: BTreeMap<String, usize>,
}

/// A held per-workspace reservation; dropping it frees the slot.
pub struct Reservation {
    locks: Arc<WorkspaceLocks>,
    name: String,
    shared: bool,
    shared_kind: String,
}

impl Drop for Reservation {
    fn drop(&mut self) {
        let mut busy = self
            .locks
            .busy
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(entry) = busy.entries.get_mut(&self.name) else {
            return;
        };
        if self.shared {
            entry.shared = entry.shared.saturating_sub(1);
            if let Some(count) = entry.shared_kinds.get_mut(&self.shared_kind) {
                *count = count.saturating_sub(1);
                if *count == 0 {
                    entry.shared_kinds.remove(&self.shared_kind);
                }
            }
        } else {
            entry.exclusive = None;
        }
        if entry.shared == 0 && entry.exclusive.is_none() {
            busy.entries.remove(&self.name);
        }
    }
}

pub struct WorkspaceLocks {
    busy: Mutex<BusySet>,
}

impl Default for WorkspaceLocks {
    fn default() -> Self {
        Self {
            busy: Mutex::new(BusySet::default()),
        }
    }
}

impl WorkspaceLocks {
    pub fn share(self) -> Arc<Self> {
        Arc::new(self)
    }

    pub fn is_reserved(&self, name: &str) -> bool {
        self.busy
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .entries
            .contains_key(name)
    }

    pub fn exclusive_kind(&self, name: &str) -> Option<String> {
        self.busy
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .entries
            .get(name)
            .and_then(|entry| entry.exclusive.clone())
    }

    pub fn shared_count(&self, name: &str) -> usize {
        self.busy
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .entries
            .get(name)
            .map(|entry| entry.shared)
            .unwrap_or(0)
    }

    /// Immediate exclusive reservation (restore/reset/down/rm/up).
    pub fn try_reserve(self: &Arc<Self>, name: &str) -> Result<Reservation, ApiError> {
        self.try_reserve_kind(name, "another operation")
    }

    pub fn try_reserve_kind(
        self: &Arc<Self>,
        name: &str,
        kind: &str,
    ) -> Result<Reservation, ApiError> {
        let mut busy = self
            .busy
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(entry) = busy.entries.get(name) {
            let detail = if let Some(exclusive) = &entry.exclusive {
                format!("with {exclusive}")
            } else {
                let kinds = entry
                    .shared_kinds
                    .iter()
                    .map(|(kind, count)| format!("{kind}×{count}"))
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("with {} shared command(s) ({kinds})", entry.shared)
            };
            return Err(ApiError::new(
                ErrorCode::SysembleBusy,
                format!("workspace `{name}` is busy {detail}"),
            )
            .with_next("wait for the current operation to finish, then retry"));
        }
        busy.entries.insert(
            name.to_string(),
            Busy {
                exclusive: Some(kind.to_string()),
                shared: 0,
                shared_kinds: BTreeMap::new(),
            },
        );
        Ok(Reservation {
            locks: Arc::clone(self),
            name: name.to_string(),
            shared: false,
            shared_kind: kind.to_string(),
        })
    }

    /// An exclusive reservation taken while commands may still be running in
    /// the workspace (design 0021): only another exclusive holder is in the
    /// way. While it is held no new command is admitted and no other
    /// exclusive operation starts; the commands already running go on. For
    /// the checkpoints of a handover, which must not wait for the agent's
    /// commands to finish.
    pub fn try_reserve_over_shared(
        self: &Arc<Self>,
        name: &str,
        kind: &str,
    ) -> Result<Reservation, ApiError> {
        let mut busy = self
            .busy
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let entry = busy.entries.entry(name.to_string()).or_default();
        if let Some(exclusive) = &entry.exclusive {
            return Err(ApiError::new(
                ErrorCode::SysembleBusy,
                format!("workspace `{name}` is busy with {exclusive}"),
            )
            .with_next("wait for the current operation to finish, then retry"));
        }
        entry.exclusive = Some(kind.to_string());
        Ok(Reservation {
            locks: Arc::clone(self),
            name: name.to_string(),
            shared: false,
            shared_kind: kind.to_string(),
        })
    }

    /// Shared command reservation; at most [`MAX_SHARED`] per workspace.
    pub fn try_shared(self: &Arc<Self>, name: &str, kind: &str) -> Result<Reservation, ApiError> {
        let mut busy = self
            .busy
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let entry = busy.entries.entry(name.to_string()).or_default();
        if let Some(exclusive) = &entry.exclusive {
            return Err(ApiError::new(
                ErrorCode::SysembleBusy,
                format!("workspace `{name}` is busy with {exclusive}"),
            )
            .with_next("wait for the current operation to finish, then retry"));
        }
        if entry.shared >= MAX_SHARED {
            return Err(ApiError::new(
                ErrorCode::SysembleBusy,
                format!(
                    "workspace `{name}` has reached the parallel command limit of {MAX_SHARED}"
                ),
            )
            .with_next("wait for one of the running commands to finish, then retry"));
        }
        entry.shared += 1;
        *entry.shared_kinds.entry(kind.to_string()).or_insert(0) += 1;
        Ok(Reservation {
            locks: Arc::clone(self),
            name: name.to_string(),
            shared: true,
            shared_kind: kind.to_string(),
        })
    }
}
