//! The data the window renders.
//!
//! All calls go through the runtime's in-process entry point as the `user`
//! (contract K3); nothing here opens the socket. The typed API structs are
//! kept whole so no runtime field is dropped on the way to the UI.

use serde::Serialize;
use serde_json::{json, Value};
use std::collections::BTreeSet;

use sysemble_api::{
    ApiError, ApprovalInfo, ApprovalListResult, EnvListItem, EnvState, EnvStatusResult,
    EnvTreeResult, HistoryQueryResult, HistoryRecord, JobListResult, JobSummary,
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
    /// The system of this computer, `macos` or `linux`: the page says some
    /// things in other words on each.
    pub host_os: &'static str,
    pub runtime: RuntimeView,
    pub stations: Vec<StationView>,
    /// `env.list` warnings (for example a temporarily unresponsive helper).
    /// Empty when there is nothing to show.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub station_warnings: Vec<String>,
    pub jobs: Vec<JobSummary>,
    /// Requests that waited for the user's approval and have an ending
    /// (approved, denied, expired, withdrawn), newest first. A job that
    /// failed because the user said no is the user's own decision, not a
    /// failure to report, and the History names each decision by what it
    /// was about; both need this list.
    pub decided: Vec<ApprovalInfo>,
    pub history: Vec<HistoryRecord>,
    /// Every runtime error seen while building this snapshot, with its code.
    pub errors: Vec<UiError>,
    pub quit: QuitView,
    pub setup: SetupView,
}

/// How many ended approvals one snapshot reads (the most `approval.list`
/// gives). Jobs are reported for a day at most and the History shows the
/// newest records, so the newest endings are the ones that matter.
pub const DECIDED_MAX: u32 = 500;

/// Build the snapshot with the read-only calls the window needs:
/// `env.list`, one `env.status` per row, `job.list`, `approval.list` for the
/// ended requests and `history.query`.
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

    let mut decided = Vec::new();
    match caller.call_in_process(
        "approval.list",
        json!({ "state": "decided", "limit": DECIDED_MAX }),
    ) {
        Ok(value) => match serde_json::from_value::<ApprovalListResult>(value) {
            Ok(list) => decided = list.approvals,
            Err(error) => push_error(
                &mut errors,
                UiError::internal("approval.list", format!("unexpected result shape: {error}")),
            ),
        },
        Err(error) => push_error(&mut errors, UiError::from_api("approval.list", error)),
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
        host_os: std::env::consts::OS,
        runtime,
        stations,
        station_warnings,
        jobs,
        decided,
        history,
        errors,
        quit: QuitView::default(),
        setup: SetupView::default(),
    }
}

/// How many trees one refresh asks for at most. Archived workspaces are kept
/// for as long as evidence names their checkpoints, so their number only
/// grows; the view is refreshed every second or two while it is open and must
/// not turn that into an unbounded number of calls.
pub const TREES_MAX: usize = 32;

/// What the Progress view draws: the `env.tree` answers, one per tree.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TreesView {
    /// Whole answers, so no field is dropped on the way to the page. No two
    /// of them hold the same workspace.
    pub trees: Vec<EnvTreeResult>,
    /// Workspaces that were not asked about because [`TREES_MAX`] trees had
    /// already been read. Zero when everything is here.
    pub left_out: usize,
    pub errors: Vec<UiError>,
}

/// Read every tree with read-only calls: `env.list` with archived workspaces
/// included, then one `env.tree` per workspace that no earlier answer already
/// covered. Workspaces that are alive are asked first, so they are the last
/// to be left out.
pub fn build_trees<C: InProcessCaller + ?Sized>(caller: &C) -> TreesView {
    let mut view = TreesView {
        trees: Vec::new(),
        left_out: 0,
        errors: Vec::new(),
    };
    let listed = match caller.call_in_process("env.list", json!({ "all": true })) {
        Ok(value) => match serde_json::from_value::<sysemble_api::EnvListResult>(value) {
            Ok(list) => list.envs,
            Err(error) => {
                view.errors.push(UiError::internal(
                    "env.list",
                    format!("unexpected result shape: {error}"),
                ));
                return view;
            }
        },
        Err(error) => {
            view.errors.push(UiError::from_api("env.list", error));
            return view;
        }
    };
    let at_rest = |state: EnvState| {
        matches!(
            state,
            EnvState::Stopped | EnvState::Failed | EnvState::Archived
        )
    };
    let (resting, alive): (Vec<_>, Vec<_>) =
        listed.into_iter().partition(|item| at_rest(item.state));

    let mut covered = BTreeSet::new();
    for item in alive.into_iter().chain(resting) {
        if covered.contains(&item.name) {
            continue;
        }
        if view.trees.len() >= TREES_MAX {
            view.left_out += 1;
            continue;
        }
        // Whatever comes back, this name has had its turn.
        covered.insert(item.name.clone());
        match caller.call_in_process("env.tree", json!({ "env": item.name })) {
            Ok(value) => match serde_json::from_value::<EnvTreeResult>(value) {
                Ok(tree) => {
                    covered.extend(
                        tree.workspaces
                            .iter()
                            .map(|workspace| workspace.name.clone()),
                    );
                    view.trees.push(tree);
                }
                Err(error) => push_error(
                    &mut view.errors,
                    UiError::internal("env.tree", format!("unexpected result shape: {error}")),
                ),
            },
            Err(error) => push_error(&mut view.errors, UiError::from_api("env.tree", error)),
        }
    }
    view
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
            "memory_mb": 4096,
            "suspended": true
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
            "warnings": [],
            "handover": {
                "taken_at": "2026-12-01T00:00:00.000Z", "returned_at": null,
                "before": "c1", "after": null, "discarded": false, "next": null
            },
            "sound": true,
            "forwards": [{
                "env": "dev", "target": null, "host": "127.0.0.1", "host_port": 18000,
                "guest_port": 8000, "since": "2026-12-01T00:00:00.000Z", "by": "agent"
            }],
            "suspend": {
                "suspended": true, "since": "2026-12-01T00:00:00.000Z", "bytes": 68000000,
                "supported": true, "resumable": false, "reason": "another host"
            }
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
        let ended = json!({
            "job": "j0000000002", "gate": "rm", "method": "env.rm", "env": "dev",
            "summary": "remove dev", "requested_at": "2026-12-01T00:00:00.000Z",
            "expires_at": "2026-12-02T00:00:00.000Z", "state": "denied",
            "decided_at": "2026-12-01T00:01:00.000Z", "note": "not now", "auth": null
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
                    "approval.list".to_string(),
                    Ok(json!({"approvals": [ended.clone()]})),
                ),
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
        assert_eq!(serde_json::to_value(&snapshot.decided[0]).unwrap(), ended);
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
                ("approval.list".to_string(), Ok(json!({"approvals": []}))),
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

    /// Answers `env.list` with the given rows and `env.tree` per workspace,
    /// and writes down what was asked.
    struct TreeCaller {
        envs: Vec<(&'static str, &'static str)>,
        /// Workspace -> the workspaces of its tree. Missing means "fails".
        trees: BTreeMap<&'static str, Vec<&'static str>>,
        asked: std::sync::Mutex<Vec<String>>,
    }

    impl TreeCaller {
        fn new(
            envs: &[(&'static str, &'static str)],
            trees: &[(&'static str, &[&'static str])],
        ) -> Self {
            Self {
                envs: envs.to_vec(),
                trees: trees
                    .iter()
                    .map(|(name, members)| (*name, members.to_vec()))
                    .collect(),
                asked: std::sync::Mutex::new(Vec::new()),
            }
        }

        fn asked(&self) -> Vec<String> {
            self.asked.lock().unwrap().clone()
        }
    }

    fn tree_node(id: &str, parent: Option<&str>) -> Value {
        let (workspace, checkpoint) = id.split_once(':').unwrap();
        json!({
            "id": id, "workspace": workspace, "checkpoint": checkpoint, "parent": parent,
            "kind": "milestone", "stage": "built", "label": "after the build",
            "created_at": "2026-12-05T10:00:00.000Z",
            "repo_commit": "0123456789abcdef0123456789abcdef01234567", "repo_dirty": true,
            "evidence": [{"id": "e3", "verdict": "fail"}], "current_of": [workspace],
            "review": null
        })
    }

    impl InProcessCaller for TreeCaller {
        fn call_in_process(&self, method: &str, params: Value) -> Result<Value, ApiError> {
            match method {
                "env.list" => {
                    assert_eq!(params, json!({"all": true}), "archived ones must be listed");
                    let envs: Vec<Value> = self
                        .envs
                        .iter()
                        .map(|(name, state)| {
                            json!({
                                "name": name, "state": state, "address": null,
                                "owner": "agent", "session": "s-1", "memory_mb": 0
                            })
                        })
                        .collect();
                    Ok(json!({ "envs": envs }))
                }
                "env.tree" => {
                    let env = params["env"].as_str().expect("env.tree names a workspace");
                    self.asked.lock().unwrap().push(env.to_string());
                    let Some(members) = self.trees.get(env) else {
                        return Err(ApiError::new(ErrorCode::SysembleNotFound, "gone meanwhile"));
                    };
                    let workspaces: Vec<Value> = members
                        .iter()
                        .map(|name| {
                            json!({"name": name, "state": "stopped", "origin": null, "position": null})
                        })
                        .collect();
                    Ok(json!({
                        "env": env,
                        "nodes": [tree_node(&format!("{}:c1", members[0]), None)],
                        "workspaces": workspaces
                    }))
                }
                other => panic!("the tree view may only read: {other}"),
            }
        }
    }

    #[test]
    fn each_tree_is_read_once_however_many_workspaces_share_it() {
        let caller = TreeCaller::new(
            &[
                ("a", "stopped"),
                ("b", "archived"),
                ("c", "ready"),
                ("d", "stopped"),
            ],
            &[
                ("a", &["a", "b"]),
                ("b", &["a", "b"]),
                ("c", &["c", "d"]),
                ("d", &["c", "d"]),
            ],
        );
        let view = build_trees(&caller);
        assert!(view.errors.is_empty(), "{:?}", view.errors);
        // The one that is alive is asked first; `b` and `d` came with others.
        assert_eq!(caller.asked(), ["c", "a"]);
        assert_eq!(view.trees.len(), 2);
        assert_eq!(view.left_out, 0);
    }

    #[test]
    fn a_tree_answer_reaches_the_page_whole() {
        let caller = TreeCaller::new(&[("dev", "ready")], &[("dev", &["dev"])]);
        let view = build_trees(&caller);
        let expected = json!({
            "env": "dev",
            "nodes": [tree_node("dev:c1", None)],
            "workspaces": [{"name": "dev", "state": "stopped", "origin": null, "position": null}]
        });
        assert_eq!(serde_json::to_value(&view.trees[0]).unwrap(), expected);
    }

    #[test]
    fn one_tree_that_cannot_be_read_does_not_hide_the_others() {
        let caller = TreeCaller::new(
            &[("gone", "stopped"), ("dev", "stopped")],
            &[("dev", &["dev"])],
        );
        let view = build_trees(&caller);
        assert_eq!(caller.asked(), ["gone", "dev"]);
        assert_eq!(view.trees.len(), 1);
        assert_eq!(view.errors.len(), 1);
        assert_eq!(view.errors[0].method, "env.tree");
        assert_eq!(view.errors[0].code, "SYSEMBLE_NOT_FOUND");
    }

    #[test]
    fn the_number_of_trees_read_in_one_refresh_is_bounded() {
        let names: Vec<&'static str> = (0..TREES_MAX + 5)
            .map(|n| &*Box::leak(format!("w{n:03}").into_boxed_str()))
            .collect();
        let envs: Vec<(&'static str, &'static str)> =
            names.iter().map(|name| (*name, "archived")).collect();
        let mut caller = TreeCaller::new(&envs, &[]);
        for name in &names {
            caller.trees.insert(name, vec![name]);
        }
        let view = build_trees(&caller);
        assert_eq!(caller.asked().len(), TREES_MAX);
        assert_eq!(view.trees.len(), TREES_MAX);
        assert_eq!(view.left_out, 5);
    }

    #[test]
    fn a_workspace_whose_tree_was_already_read_is_not_counted_as_left_out() {
        // TREES_MAX trees are read; one more workspace belongs to the first
        // of them, so its tree is already on the page.
        let mut names: Vec<&'static str> = (0..TREES_MAX)
            .map(|n| &*Box::leak(format!("w{n:03}").into_boxed_str()))
            .collect();
        names.push("x");
        let envs: Vec<(&'static str, &'static str)> =
            names.iter().map(|name| (*name, "archived")).collect();
        let mut caller = TreeCaller::new(&envs, &[]);
        for name in &names[..TREES_MAX] {
            caller.trees.insert(name, vec![name]);
        }
        caller.trees.insert(names[0], vec![names[0], "x"]);
        let view = build_trees(&caller);
        assert_eq!(caller.asked().len(), TREES_MAX);
        assert_eq!(view.left_out, 0);
    }

    #[test]
    fn a_failed_listing_is_an_error_and_no_tree_is_asked_for() {
        struct Down;
        impl InProcessCaller for Down {
            fn call_in_process(&self, method: &str, _params: Value) -> Result<Value, ApiError> {
                assert_eq!(method, "env.list");
                Err(ApiError::new(ErrorCode::SysembleNotReady, "starting"))
            }
        }
        let view = build_trees(&Down);
        assert!(view.trees.is_empty());
        assert_eq!(view.errors[0].code, "SYSEMBLE_NOT_READY");
    }
}
