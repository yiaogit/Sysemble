//! The `target.*` methods (M2 contract L5; design 0008 §5.4).
//!
//! Before the driver is asked anything, the workspace is checked the way M1
//! checks it for a command: it has to exist (`SYSEMBLE_NOT_FOUND`), must not
//! be archived (`SYSEMBLE_PROTECTED`) and has to be ready (`SYSEMBLE_BUSY`).
//! One `target.*` call runs per workspace at a time; a second one is told to
//! retry rather than made to wait behind a start that can take many seconds.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use sysemble_api::{
    ApiError, ErrorCode, TargetDownParams, TargetDownResult, TargetQueryParams, TargetSerialParams,
    TargetSerialResult, TargetStatusResult, TargetUpParams, TargetUpResult,
};

use super::{checkpoint, Supervisor};
use crate::exec::{CapturedOutput, ExecError, ExecRequest, Executor, WorkspaceAccess};
use crate::nodes::repo::{open_root, read_small};
use crate::target::exchange::Exchange;
use crate::target::guest::{GuestDriver, ToolRunner, EXCHANGE_NAME, GUEST_EXCHANGE_DIR};
use crate::target::launch::in_workspace;
use crate::target::service::{Target, DEFINITION_MAX_BYTES};
use crate::target::store::TargetStore;
use crate::target::TargetDriver;

/// Runs the delivered tool in a workspace through the executor.
struct ExecutorRunner {
    executor: Arc<dyn Executor>,
    access: WorkspaceAccess,
}

impl ToolRunner for ExecutorRunner {
    fn run(&self, args: &[String], timeout: Duration) -> Result<CapturedOutput, ExecError> {
        let mut argv = vec![checkpoint::GUEST_TOOL.to_string(), "target".to_string()];
        argv.extend_from_slice(args);
        self.executor.capture(
            &self.access,
            &ExecRequest {
                argv,
                env: BTreeMap::new(),
                timeout: Some(timeout),
            },
        )
    }
}

/// Marks a workspace as having a `target.*` call in progress.
struct TargetCall<'a> {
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
    fn targets_root(&self) -> std::path::PathBuf {
        self.config.home.join("targets")
    }

    /// Drop what the host knows about the target of `name`. Called whenever
    /// the workspace's machine goes away or its disk is replaced: the target
    /// ran inside it and is gone with it. A state directory the disk may
    /// still carry is cleared by the driver the next time one is created.
    pub(crate) fn forget_target(&self, name: &str) {
        let _ = TargetStore::new(&self.targets_root(), name).remove();
    }

    fn begin_target_call(&self, name: &str) -> Result<TargetCall<'_>, ApiError> {
        let mut calls = self
            .target_calls
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if !calls.insert(name.to_string()) {
            return Err(ApiError::new(
                ErrorCode::SysembleBusy,
                format!("another target operation is in progress in workspace `{name}`"),
            )
            .with_next("retry in a moment"));
        }
        Ok(TargetCall {
            supervisor: self,
            name: name.to_string(),
        })
    }

    fn target_driver(&self, access: &WorkspaceAccess) -> Result<Arc<dyn TargetDriver>, ApiError> {
        if let Some(driver) = &self.config.target_driver {
            return Ok(Arc::clone(driver));
        }
        self.ensure_guest_tool(access)?;
        let control = access.control_dir.as_path();
        let opened = match (
            control.parent(),
            control.file_name().and_then(|name| name.to_str()),
        ) {
            (Some(root), Some(shared)) => {
                Exchange::open(root, shared, EXCHANGE_NAME, GUEST_EXCHANGE_DIR)
            }
            _ => Err(crate::target::DriverError::malformed(
                "the workspace has no control directory",
            )),
        };
        let exchange = opened.map_err(|error| ApiError::internal(error.message))?;
        Ok(Arc::new(GuestDriver::new(
            Box::new(ExecutorRunner {
                executor: Arc::clone(&self.config.executor),
                access: access.clone(),
            }),
            exchange,
        )))
    }

    /// The text of the definition file `relative` (a path under the
    /// workspace's `/work`), read from the shared directory on the host.
    /// That directory is writable from inside the workspace, so the file is
    /// read like the files under `.git` are: no symbolic link is followed on
    /// the way, only a regular file with one name is read, and never more
    /// than a definition can be.
    fn read_definition(&self, repo_host: &str, relative: &str) -> Result<Vec<u8>, ApiError> {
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

    /// Run `action` on the target of the workspace `env` names.
    fn with_target<T>(
        &self,
        env: Option<&str>,
        session: &str,
        kind: &str,
        action: impl FnOnce(&Target<'_>, &super::WorkspaceRecord) -> Result<T, ApiError>,
    ) -> Result<T, ApiError> {
        let name = self.resolve_for_operation(env, session)?;
        let (record, access) = self.ready_access(&name)?;
        // Keeps the workspace from being stopped or replaced underneath.
        let _reservation = self.reserve_shared(&name, kind)?;
        let _call = self.begin_target_call(&name)?;
        let driver = self.target_driver(&access)?;
        let target = Target {
            name: &name,
            store: TargetStore::new(&self.targets_root(), &name),
            driver: driver.as_ref(),
        };
        action(&target, &record)
    }

    pub fn target_up(
        &self,
        params: &TargetUpParams,
        session: &str,
    ) -> Result<TargetUpResult, ApiError> {
        self.with_target(
            params.env.as_deref(),
            session,
            "target.up",
            |target, record| match &params.file {
                Some(file) => {
                    let text = self.read_definition(&record.repo.host, file)?;
                    target.up_new(&text, record.memory_mb, &in_workspace)
                }
                None => target.up_again(),
            },
        )
    }

    pub fn target_status(
        &self,
        params: &TargetQueryParams,
        session: &str,
    ) -> Result<TargetStatusResult, ApiError> {
        self.with_target(
            params.env.as_deref(),
            session,
            "target.status",
            |target, _| target.status(),
        )
    }

    pub fn target_down(
        &self,
        params: &TargetDownParams,
        session: &str,
    ) -> Result<TargetDownResult, ApiError> {
        self.with_target(
            params.env.as_deref(),
            session,
            "target.down",
            |target, _| target.down(params.keep),
        )
    }

    pub fn target_serial(
        &self,
        params: &TargetSerialParams,
        session: &str,
    ) -> Result<TargetSerialResult, ApiError> {
        self.with_target(
            params.env.as_deref(),
            session,
            "target.serial",
            |target, _| target.serial(params.since, params.tail),
        )
    }
}
