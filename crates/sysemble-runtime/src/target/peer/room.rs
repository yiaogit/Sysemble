//! The memory of virtual machines, counted from before they are launched
//! until they are gone (MP contract item 6, MP2 contract item 8).
//!
//! Whoever is about to launch a machine holds a [`Room`] under the machine's
//! label, taken in one step with the budget check; the machine holds one of
//! its own from its launch on. Several may be held under one label (a job
//! that starts its machine again and again, and the machine): the label then
//! takes the most any of them asks for, once. A room that is dropped is
//! given back, so every way out of a start gives it back.
//!
//! This says who takes memory and nothing else. Whether a machine runs is
//! asked of the machines ([`super::PeerMachines::running`]).

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};

use crate::supervisor::window::INSTALL_KEY;

/// How far the machine is that a room is held for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    /// None at this moment: held by a job that has one or will.
    Kept,
    /// About to be launched, or launched and not yet up.
    Starting,
    Running,
}

#[derive(Debug)]
struct Hold {
    label: String,
    memory_mb: u64,
    stage: Stage,
}

#[derive(Debug, Default)]
struct Held {
    next: u64,
    holds: BTreeMap<u64, Hold>,
}

/// Who takes memory, by label.
#[derive(Debug, Default)]
pub struct Rooms {
    held: Mutex<Held>,
}

/// What an installation machine is called to whoever it leaves no room.
const INSTALLATION: &str = "a system the user is installing";

/// One label and the memory it takes.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Occupant {
    pub label: String,
    pub memory_mb: u64,
    /// A machine is being started under it and none runs yet.
    pub starting: bool,
}

impl Occupant {
    /// How a refusal names it. Agents read refusals too, and are not told
    /// which systems the user is installing (design 0031 §2).
    pub fn said(&self) -> String {
        if self.label.starts_with(INSTALL_KEY) {
            INSTALLATION.to_string()
        } else if self.starting {
            format!("starting {}", self.label)
        } else {
            self.label.clone()
        }
    }
}

impl Rooms {
    fn held(&self) -> MutexGuard<'_, Held> {
        self.held
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Hold `memory_mb` under `label`. Checks nothing: that is for the
    /// caller, who lets no other start in between.
    pub fn hold(self: &Arc<Self>, label: &str, memory_mb: u64, stage: Stage) -> Room {
        let mut held = self.held();
        let id = held.next;
        held.next += 1;
        held.holds.insert(
            id,
            Hold {
                label: label.to_string(),
                memory_mb,
                stage,
            },
        );
        drop(held);
        Room {
            rooms: Arc::clone(self),
            id,
        }
    }

    /// Everyone who takes memory now, in the order of the labels.
    pub fn occupants(&self) -> Vec<Occupant> {
        let held = self.held();
        let mut by_label: BTreeMap<&str, (u64, bool, bool)> = BTreeMap::new();
        for hold in held.holds.values() {
            let (memory_mb, starting, running) = by_label.entry(&hold.label).or_default();
            *memory_mb = (*memory_mb).max(hold.memory_mb);
            *starting |= hold.stage == Stage::Starting;
            *running |= hold.stage == Stage::Running;
        }
        by_label
            .into_iter()
            .map(|(label, (memory_mb, starting, running))| Occupant {
                label: label.to_string(),
                memory_mb,
                starting: starting && !running,
            })
            .collect()
    }
}

/// Memory held under a label until this is dropped.
#[derive(Debug)]
pub struct Room {
    rooms: Arc<Rooms>,
    id: u64,
}

impl Room {
    /// Hold it under `label`, at `stage`, from now on.
    pub fn becomes(&self, label: &str, stage: Stage) {
        if let Some(hold) = self.rooms.held().holds.get_mut(&self.id) {
            hold.label = label.to_string();
            hold.stage = stage;
        }
    }
}

impl Drop for Room {
    fn drop(&mut self) {
        self.rooms.held().holds.remove(&self.id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_label_is_counted_once_at_its_most_until_the_last_room_is_dropped() {
        let rooms = Arc::new(Rooms::default());
        let seen = || {
            rooms
                .occupants()
                .into_iter()
                .map(|one| (one.said(), one.memory_mb))
                .collect::<Vec<_>>()
        };
        let job = rooms.hold("verdict:new", 512, Stage::Starting);
        assert_eq!(seen(), [("starting verdict:new".to_string(), 512)]);
        job.becomes("verdict:j1", Stage::Kept);
        assert_eq!(seen(), [("verdict:j1".to_string(), 512)]);
        let machine = rooms.hold("verdict:j1", 1024, Stage::Starting);
        assert_eq!(seen(), [("starting verdict:j1".to_string(), 1024)]);
        machine.becomes("verdict:j1", Stage::Running);
        let again = rooms.hold("verdict:j1", 512, Stage::Starting);
        assert_eq!(seen(), [("verdict:j1".to_string(), 1024)]);
        drop((again, machine));
        assert_eq!(seen(), [("verdict:j1".to_string(), 512)]);
        drop(job);
        assert!(seen().is_empty());
    }
}
