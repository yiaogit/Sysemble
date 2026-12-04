//! The data the window renders.
//!
//! All calls go through the runtime's in-process entry point as the `user`
//! (contract K3); nothing here opens the socket. The typed API structs are
//! kept whole so no runtime field is dropped on the way to the UI.

use serde::Serialize;
use serde_json::{json, Value};
use sysemble_api::{
    ApiError, EnvListItem, EnvStatusResult, HistoryQueryResult, HistoryRecord, JobListResult,
    JobSummary,
};

use super::components::ComponentStatus;
use super::quit::{QuitPlan, QuitState};
use super::setup::SetupView;

/// Anything that can run a method as the app's in-process user. The real host
/// implements this over `RuntimeHandle::call_in_process`; tests substitute a
/// fake to produce failures deterministically.
pub trait InProcessCaller {
    fn call_in_process(&self, method: &str, params: Value) -> Result<Value, ApiError>;
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct UiError {
    pub method: String,
    pub code: String,
    pub message: String,
    pub retryable: bool,
    pub next: Option<String>,
}

impl UiError {
    pub fn from_api(method: &str, error: ApiError) -> Self {
        let retryable = error.code.retryable();
        Self {
            method: method.to_string(),
            code: error.code.as_str().to_string(),
            message: error.message,
            retryable,
            next: error.next,
        }
    }

    pub fn internal(method: &str, message: impl Into<String>) -> Self {
        Self {
            method: method.to_string(),
            code: sysemble_api::ErrorCode::SysembleInternal
                .as_str()
                .to_string(),
            message: message.into(),
            retryable: false,
            next: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RuntimeView {
    pub ready: bool,
    pub socket: String,
    pub home: String,
    pub app_version: String,
    pub background: bool,
    /// When this host started, in milliseconds since the Unix epoch. It is
    /// the same in every snapshot: the page redraws whenever two snapshots
    /// differ, so nothing here may tick on its own.
    pub started_ms: u64,
    pub components: Vec<ComponentStatus>,
    /// Only the components that could not be found.
    pub missing: Vec<ComponentStatus>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StationView {
    /// The full `env.list` row (name, state, address, owner, session, memory).
    pub list: EnvListItem,
    /// The full `env.status` result (address, channels, helper state, ...).
    pub status: Option<EnvStatusResult>,
    /// A per-station status failure, kept next to the row instead of aborting
    /// the whole refresh.
    pub status_error: Option<UiError>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct QuitView {
    pub state: QuitState,
    pub plan: Option<QuitPlan>,
}

impl Default for QuitView {
    fn default() -> Self {
        Self {
            state: QuitState::Running,
            plan: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DashboardSnapshot {
    pub runtime: RuntimeView,
    pub stations: Vec<StationView>,
    /// `env.list` warnings (for example a temporarily unresponsive helper).
    /// Empty when there is nothing to show.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub station_warnings: Vec<String>,
    pub jobs: Vec<JobSummary>,
    pub history: Vec<HistoryRecord>,
    /// Every runtime error seen while building this snapshot, with its code.
    pub errors: Vec<UiError>,
    pub quit: QuitView,
    pub setup: SetupView,
}

/// Build the snapshot with the read-only calls the window needs:
/// `env.list`, one `env.status` per row, `job.list` and `history.query`.
pub fn build_dashboard<C: InProcessCaller + ?Sized>(
    caller: &C,
    runtime: RuntimeView,
) -> DashboardSnapshot {
    let mut errors = Vec::new();

    let mut stations = Vec::new();
    let mut station_warnings = Vec::new();
    match caller.call_in_process("env.list", json!({})) {
        Ok(value) => match serde_json::from_value::<sysemble_api::EnvListResult>(value) {
            Ok(list) => {
                station_warnings = list.warnings;
                for item in list.envs {
                    let name = item.name.clone();
                    let mut view = StationView {
                        list: item,
                        status: None,
                        status_error: None,
                    };
                    match caller.call_in_process("env.status", json!({ "env": name })) {
                        Ok(value) => match serde_json::from_value::<EnvStatusResult>(value) {
                            Ok(status) => view.status = Some(status),
                            Err(error) => {
                                let error = UiError::internal(
                                    "env.status",
                                    format!("unexpected result shape: {error}"),
                                );
                                push_error(&mut errors, error.clone());
                                view.status_error = Some(error);
                            }
                        },
                        Err(error) => {
                            let error = UiError::from_api("env.status", error);
                            push_error(&mut errors, error.clone());
                            view.status_error = Some(error);
                        }
                    }
                    stations.push(view);
                }
            }
            Err(error) => push_error(
                &mut errors,
                UiError::internal("env.list", format!("unexpected result shape: {error}")),
            ),
        },
        Err(error) => push_error(&mut errors, UiError::from_api("env.list", error)),
    }

    let mut jobs = Vec::new();
    match caller.call_in_process("job.list", json!({})) {
        Ok(value) => match serde_json::from_value::<JobListResult>(value) {
            Ok(list) => jobs = list.jobs,
            Err(error) => push_error(
                &mut errors,
                UiError::internal("job.list", format!("unexpected result shape: {error}")),
            ),
        },
        Err(error) => push_error(&mut errors, UiError::from_api("job.list", error)),
    }

    let mut history = Vec::new();
    match caller.call_in_process("history.query", json!({ "limit": 50 })) {
        Ok(value) => match serde_json::from_value::<HistoryQueryResult>(value) {
            Ok(result) => history = result.records,
            Err(error) => push_error(
                &mut errors,
                UiError::internal("history.query", format!("unexpected result shape: {error}")),
            ),
        },
        Err(error) => push_error(&mut errors, UiError::from_api("history.query", error)),
    }

    DashboardSnapshot {
        runtime,
        stations,
        station_warnings,
        jobs,
        history,
        errors,
        quit: QuitView::default(),
        setup: SetupView::default(),
    }
}

fn push_error(errors: &mut Vec<UiError>, error: UiError) {
    if errors.iter().any(|existing| {
        existing.method == error.method
            && existing.code == error.code
            && existing.message == error.message
    }) {
        return;
    }
    errors.push(error);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    use serde_json::json;
    use sysemble_api::ErrorCode;

    #[derive(Default)]
    struct FakeCaller {
        results: BTreeMap<String, Result<Value, ApiError>>,
    }

    impl InProcessCaller for FakeCaller {
        fn call_in_process(&self, method: &str, _params: Value) -> Result<Value, ApiError> {
            self.results
                .get(method)
                .cloned()
                .unwrap_or_else(|| panic!("unexpected method {method}"))
        }
    }

    fn runtime() -> RuntimeView {
        RuntimeView {
            ready: true,
            socket: "/tmp/x/run/api.sock".to_string(),
            home: "/tmp/x".to_string(),
            app_version: "0.0.1".to_string(),
            background: false,
            started_ms: 0,
            components: Vec::new(),
            missing: Vec::new(),
        }
    }

    #[test]
    fn keeps_every_field_of_the_runtime_answers() {
        let list_item = json!({
            "name": "dev",
            "state": "ready",
            "address": "192.168.64.200",
            "owner": "user",
            "session": "s-1",
            "memory_mb": 4096
        });
        let status = json!({
            "name": "dev", "id": "id-1", "state": "ready", "ready": true,
            "address": "192.168.64.200", "owner": "user", "session": "s-1",
            "created_at": "2026-12-01T00:00:00.000Z", "cpus": 4, "memory_mb": 4096,
            "repo": {"host": "/tmp/repo", "guest": "/work", "access": "rw", "host_uid": 501, "host_gid": 20},
            "channels": {"repo": "rw", "network": "on", "credentials": "none"},
            "image": "sysemble-vm:0.4.0", "image_dir": "/tmp/image", "mac": "02:00:00:00:00:01",
            "base": {"ref": "sysemble-vm:0.4.0", "disk_sha256": "abc"},
            "ssh": {"host": "192.168.64.200", "port": 22, "user": "dev", "key": "/tmp/key", "known_hosts": "/tmp/known_hosts", "command": "ssh dev@192.168.64.200"},
            "helper": {"state": "running", "pid": 42, "boot_id": "b", "ready": true, "paused": false, "stop_reason": null, "shutdown_graceful": null, "shutdown_ms": null},
            "warnings": []
        });
        let job = json!({
            "job": "j0000000001", "kind": "env.up", "state": "running",
            "env": "dev", "created_at": "2026-12-01T00:00:00.000Z"
        });
        let record = json!({
            "seq": 1, "ts": "2026-12-01T00:00:00.000Z", "session": "s-1",
            "actor": "user", "method": "env.takeover", "target": "dev",
            "params_sha256": "abc", "summary": "takeover dev", "result": "ok",
            "duration_ms": 3, "job": null, "prev": "0", "hash": "1"
        });

        let caller = FakeCaller {
            results: BTreeMap::from([
                (
                    "env.list".to_string(),
                    Ok(json!({
                        "envs": [list_item.clone()],
                        "warnings": ["workspace `dev`: helper is temporarily unresponsive"]
                    })),
                ),
                ("env.status".to_string(), Ok(status.clone())),
                ("job.list".to_string(), Ok(json!({"jobs": [job.clone()]}))),
                (
                    "history.query".to_string(),
                    Ok(json!({
                        "records": [record.clone()], "matched": 1, "returned": 1, "truncated": false
                    })),
                ),
            ]),
        };

        let snapshot = build_dashboard(&caller, runtime());
        assert!(snapshot.errors.is_empty(), "{:?}", snapshot.errors);
        assert_eq!(
            snapshot.station_warnings,
            vec!["workspace `dev`: helper is temporarily unresponsive"]
        );

        // Round-trip the API types: every field survives, not only the ones
        // the table displays.
        assert_eq!(
            serde_json::to_value(&snapshot.stations[0].list).unwrap(),
            list_item
        );
        assert_eq!(
            serde_json::to_value(snapshot.stations[0].status.as_ref().unwrap()).unwrap(),
            status
        );
        assert_eq!(serde_json::to_value(&snapshot.jobs[0]).unwrap(), job);
        assert_eq!(serde_json::to_value(&snapshot.history[0]).unwrap(), record);
    }

    #[test]
    fn runtime_errors_keep_their_code_and_message() {
        let list_item = json!({
            "name": "dev", "state": "ready", "address": null, "owner": "agent",
            "session": "s-1", "memory_mb": 2048
        });
        let status_error = ApiError::new(ErrorCode::SysembleUserInControl, "controlled by user")
            .with_next("hand control back");
        let caller = FakeCaller {
            results: BTreeMap::from([
                ("env.list".to_string(), Ok(json!({"envs": [list_item]}))),
                ("env.status".to_string(), Err(status_error)),
                (
                    "job.list".to_string(),
                    Err(ApiError::new(ErrorCode::SysembleNotReady, "restoring")),
                ),
                (
                    "history.query".to_string(),
                    Ok(json!({"records": [], "matched": 0, "returned": 0, "truncated": false})),
                ),
            ]),
        };

        let snapshot = build_dashboard(&caller, runtime());
        let row_error = snapshot.stations[0]
            .status_error
            .as_ref()
            .expect("per-station error");
        assert_eq!(row_error.code, "SYSEMBLE_USER_IN_CONTROL");
        assert_eq!(row_error.message, "controlled by user");
        assert_eq!(row_error.next.as_deref(), Some("hand control back"));
        assert!(snapshot
            .errors
            .iter()
            .any(|error| error.method == "env.status" && error.code == "SYSEMBLE_USER_IN_CONTROL"));
        let job_error = snapshot
            .errors
            .iter()
            .find(|error| error.method == "job.list")
            .expect("job.list error");
        assert_eq!(job_error.code, "SYSEMBLE_NOT_READY");
        assert!(job_error.retryable);
    }
}
