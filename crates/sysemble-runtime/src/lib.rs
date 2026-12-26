//! Sysemble runtime kernel.
//!
//! This round provides the skeleton: the local Unix-socket service (contract
//! K3), request dispatch and the method registry checks (K4), the operation
//! log (K11), the readiness gate and the control-ownership hook. Workspace
//! supervision, execution and jobs arrive in later rounds; every method in
//! the registry already has a handler, and everything not implemented in this
//! build returns `SYSEMBLE_INTERNAL` with the agreed message.
//!
//! The crate deliberately contains no GUI and no async runtime. It is linked
//! by the app, by the headless test host and by the tests.

pub mod approval;
pub mod archive;
pub mod artifacts;
pub mod audit;
pub mod baseline;
pub mod bisect;
pub mod bundle;
pub mod check;
pub mod control;
pub mod credential;
pub mod diff;
pub mod disks;
pub mod doctor;
pub mod evidence;
pub mod exec;
pub mod files;
pub mod gc;
pub mod home;
pub mod i18n;
pub mod inspect;
pub mod inventory;
pub mod jobs;
pub mod local_images;
pub mod names;
pub mod nodes;
pub mod offline;
pub mod oplog;
#[cfg(target_os = "linux")]
mod reflink;
pub mod replay;
pub mod review;
pub mod runner;
pub mod server;
pub mod stages;
pub mod supervisor;
pub mod target;

pub use control::{NoOwnership, OwnershipLookup};
pub use home::{default_home, home_from_env, HomeLayout};
pub use oplog::{Oplog, OplogEntry, OplogError, QueryFilters};
pub use server::{
    start_runtime, InProcessIdentity, Runtime, RuntimeConfig, RuntimeError, RuntimeHandle,
};
pub use supervisor::{Supervisor, SupervisorConfig};

/// The single runtime default image reference (K16/R5). `sysemble-env` keeps
/// its own M0 `DEFAULT_IMAGE` (0.3.0) for the direct legacy path.
pub const DEFAULT_IMAGE_REF: &str = "sysemble-vm:0.5.0";

/// Prefix the desktop installer uses for in-flight image directories under
/// `$SYSEMBLE_HOME/images/` (matches `apps/desktop` `TEMP_PREFIX`).
pub const IMAGE_INSTALL_TEMP_PREFIX: &str = ".tmp-";
