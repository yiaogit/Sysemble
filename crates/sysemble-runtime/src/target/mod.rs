//! Targets under test, host side (design 0008 §5).
//!
//! The emulator runs inside a virtual machine — a workspace when an agent is
//! trying things out, the sealed checker when a verdict is made. Everything
//! that talks to the emulator is done there by `sysemble-guest target …`;
//! this module turns a target definition into the launch description that
//! tool takes, calls it, and treats whatever comes back as untrusted data.
//!
//! * [`launch`] — the launch description and how a definition becomes one.
//! * [`driver`] — the driver interface: one method per subcommand.
//! * [`service`] — what the `target.*` methods do with all of the above.
//! * [`saves`] — save points: taking one, going back, comparing two.
//! * [`store`] — what the host keeps about a target.
//! * [`roster`] — the targets and named networks of one workspace.
//! * [`text`] — serial output as text, control sequences removed.
//! * [`progress`] — what is seen, handed to the judgment of boot stages.
//! * [`wire`] — reading the tool's one-line answers, strictly.
//! * [`exchange`] — the shared directory files pass through, read with
//!   suspicion.
//! * [`guest`] — the real driver: the tool run inside the virtual machine.
//! * [`fake`] — a stand-in driver that keeps one target in memory, for tests.
//! * [`peer`] — the driver of a target that runs on the host beside the
//!   workspace (design 0025).

pub mod change;
pub mod cp437;
pub mod driver;
pub mod exchange;
pub mod fake;
pub mod frames;
pub mod guest;
pub mod input;
pub mod keys;
pub mod launch;
pub mod look;
pub mod outside;
pub mod peer;
pub mod picture;
pub mod progress;
pub mod reach;
pub mod recognize;
pub mod roster;
pub mod saves;
pub mod screen;
pub mod service;
pub mod store;
pub mod text;
pub mod wait;
pub mod wire;

pub use driver::{
    DownReport, DriverError, DriverErrorKind, EmulatorInfo, ExitBy, ExitInfo, Frame, NetUp,
    NetUpReport, PresentStatus, SerialChunk, StatusReport, StopReason, TargetDriver, TextBuffer,
    UpReport, Was,
};
pub use fake::FakeTarget;
pub use guest::{GuestDriver, ToolRunner};
pub use launch::{
    in_workspace, media_of, translate, Instance, LaunchDisk, LaunchNic, LaunchSpec, MainImage,
    Media, Seat, LAUNCH_VERSION, LAUNCH_VERSION_POINTER, LAUNCH_VERSION_V1,
};
