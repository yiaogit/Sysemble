//! `state.json`: what the runtime reads to tell which process serves a machine
//! and how it ended. Written atomically, always with every field.

/// The helper's own life, not the guest's: pausing does not change it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lifecycle {
    Starting,
    Running,
    Stopped,
    Failed,
    Crashed,
}
