//! Quit policy: what has to be stopped, and the confirmation state machine.
//!
//! The decision is plain Rust so it can be tested without a window. The Tauri
//! layer only renders the plan and calls the same `request`/`cancel`/`confirm`
//! transitions from every entry point it can intercept.

use serde::Serialize;
use sysemble_api::{EnvListItem, EnvState, InstallState, InstallStatus, JobState, JobSummary};

use super::dashboard::UiError;

/// Everything the confirmation dialog needs to say.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct QuitPlan {
    pub needs_confirmation: bool,
    /// Workspaces whose state is not stopped/failed. A suspended one is
    /// stopped (design 0028): quitting leaves it as it is.
    pub running_envs: Vec<String>,
    /// Jobs still queued or running.
    pub running_jobs: Vec<String>,
    /// Installation machines that run (design 0031 §4): their power goes
    /// with the runtime, they are not shut down.
    pub running_installs: Vec<String>,
    /// Installations being made into a local image, which would be broken
    /// off; it can be done again.
    pub finishing_installs: Vec<String>,
    /// Human-readable confirmation text. Empty when no confirmation is needed.
    pub message: String,
}

impl QuitPlan {
    pub fn direct() -> Self {
        Self {
            needs_confirmation: false,
            running_envs: Vec::new(),
            running_jobs: Vec::new(),
            running_installs: Vec::new(),
            finishing_installs: Vec::new(),
            message: String::new(),
        }
    }

    /// Build a plan from the two read-only listings. A listing error makes the
    /// plan conservative: quitting may stop work we could not enumerate, so it
    /// asks first and says so.
    pub fn evaluate(
        stations: &[EnvListItem],
        jobs: &[JobSummary],
        station_error: Option<&UiError>,
        job_error: Option<&UiError>,
    ) -> Self {
        let running_envs: Vec<String> = stations
            .iter()
            .filter(|station| active_state(station.state))
            .map(|station| station.name.clone())
            .collect();
        let running_jobs: Vec<String> = jobs
            .iter()
            .filter(|job| matches!(job.state, JobState::Queued | JobState::Running))
            .map(|job| job.job.clone())
            .collect();

        let mut problems = Vec::new();
        if let Some(error) = station_error {
            problems.push(format!(
                "the workspace list could not be read ({}: {})",
                error.code, error.message
            ));
        }
        if let Some(error) = job_error {
            problems.push(format!(
                "the job list could not be read ({}: {})",
                error.code, error.message
            ));
        }

        let needs_confirmation =
            !running_envs.is_empty() || !running_jobs.is_empty() || !problems.is_empty();
        if !needs_confirmation {
            return Self::direct();
        }

        let mut lines = Vec::new();
        if !running_envs.is_empty() {
            lines.push(format!(
                "{} workspace(s) still running: {}.",
                running_envs.len(),
                running_envs.join(", ")
            ));
        }
        if !running_jobs.is_empty() {
            lines.push(format!(
                "{} job(s) still running: {}.",
                running_jobs.len(),
                running_jobs.join(", ")
            ));
        }
        if !problems.is_empty() {
            lines.push(format!("{}.", problems.join("; ")));
        }
        lines.push(
            "Quitting stops the Sysemble runtime and shuts these workspaces down (the virtual \
             machines get a normal shutdown)."
                .to_string(),
        );
        Self {
            needs_confirmation: true,
            running_envs,
            running_jobs,
            running_installs: Vec::new(),
            finishing_installs: Vec::new(),
            message: lines.join("\n"),
        }
    }

    /// The plan with the installations taken in. As with the other two
    /// listings, not knowing them is a reason to ask.
    pub fn with_installs(mut self, installs: &[InstallStatus], error: Option<&UiError>) -> Self {
        let named = |state: InstallState| -> Vec<String> {
            installs
                .iter()
                .filter(|install| install.state == state)
                .map(|install| install.name.clone())
                .collect()
        };
        self.running_installs = named(InstallState::Running);
        self.finishing_installs = named(InstallState::Finishing);
        let mut lines = Vec::new();
        if !self.running_installs.is_empty() {
            lines.push(format!(
                "{} installation machine(s) still running: {}. Quitting cuts their power: what \
                 is not yet written to disk is lost.",
                self.running_installs.len(),
                self.running_installs.join(", ")
            ));
        }
        if !self.finishing_installs.is_empty() {
            lines.push(format!(
                "Being made into a local image: {}. Quitting breaks this off; the installation \
                 is kept.",
                self.finishing_installs.join(", ")
            ));
        }
        if let Some(error) = error {
            lines.push(format!(
                "the list of installations could not be read ({}: {}).",
                error.code, error.message
            ));
        }
        if !lines.is_empty() {
            self.needs_confirmation = true;
            if !self.message.is_empty() {
                lines.insert(0, std::mem::take(&mut self.message));
            }
            self.message = lines.join("\n");
        }
        self
    }
}

fn active_state(state: EnvState) -> bool {
    // An archived workspace has no live disk and nothing running.
    !matches!(
        state,
        EnvState::Stopped | EnvState::Failed | EnvState::Archived
    )
}

/// The state shown to the UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum QuitState {
    Running,
    Confirming,
    Quitting,
}

impl QuitState {
    pub fn label(self) -> &'static str {
        match self {
            QuitState::Running => "running",
            QuitState::Confirming => "confirming",
            QuitState::Quitting => "quitting",
        }
    }
}

/// One step of the quit state machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QuitAction {
    /// Nothing is running; stop the runtime and exit.
    ExitNow,
    /// Ask the user first.
    Confirm(QuitPlan),
    /// The confirmation is already on screen.
    AlreadyConfirming(QuitPlan),
    /// A shutdown is already in progress.
    AlreadyQuitting,
}

#[derive(Debug)]
pub struct QuitMachine {
    state: QuitState,
    plan: Option<QuitPlan>,
}

impl Default for QuitMachine {
    fn default() -> Self {
        Self {
            state: QuitState::Running,
            plan: None,
        }
    }
}

impl QuitMachine {
    pub fn state(&self) -> QuitState {
        self.state
    }

    pub fn plan(&self) -> Option<&QuitPlan> {
        self.plan.as_ref()
    }

    /// Apply a freshly computed plan.
    pub fn request(&mut self, plan: QuitPlan) -> QuitAction {
        match self.state {
            QuitState::Quitting => QuitAction::AlreadyQuitting,
            QuitState::Confirming => {
                QuitAction::AlreadyConfirming(self.plan.clone().unwrap_or_else(QuitPlan::direct))
            }
            QuitState::Running => {
                if plan.needs_confirmation {
                    self.state = QuitState::Confirming;
                    self.plan = Some(plan.clone());
                    QuitAction::Confirm(plan)
                } else {
                    self.state = QuitState::Quitting;
                    self.plan = Some(plan);
                    QuitAction::ExitNow
                }
            }
        }
    }

    /// Force the shutdown path without a confirmation. Used for OS signals,
    /// where there is no time to ask.
    pub fn force(&mut self) -> bool {
        if self.state == QuitState::Quitting {
            return false;
        }
        self.state = QuitState::Quitting;
        self.plan = Some(QuitPlan::direct());
        true
    }

    /// The user dismissed the confirmation. Returns whether a plan was
    /// cancelled (and therefore whether the app keeps running).
    pub fn cancel(&mut self) -> bool {
        if self.state != QuitState::Confirming {
            return false;
        }
        self.state = QuitState::Running;
        self.plan = None;
        true
    }

    /// The user confirmed. Returns the plan that was confirmed.
    pub fn confirm(&mut self) -> Option<QuitPlan> {
        if self.state != QuitState::Confirming {
            return None;
        }
        self.state = QuitState::Quitting;
        self.plan.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn station(name: &str, state: EnvState) -> EnvListItem {
        serde_json::from_value(json!({
            "name": name,
            "state": state,
            "address": null,
            "owner": "agent",
            "session": "s-test",
            "memory_mb": 4096
        }))
        .unwrap()
    }

    fn job(id: &str, state: JobState) -> JobSummary {
        serde_json::from_value(json!({
            "job": id,
            "kind": "env.up",
            "state": state,
            "env": "dev",
            "created_at": "2026-12-01T00:00:00.000Z"
        }))
        .unwrap()
    }

    #[test]
    fn nothing_running_exits_without_confirmation() {
        let plan = QuitPlan::evaluate(
            &[station("old", EnvState::Stopped)],
            &[job("j0000000001", JobState::Succeeded)],
            None,
            None,
        );
        assert!(!plan.needs_confirmation);
        assert!(plan.message.is_empty());

        let mut machine = QuitMachine::default();
        assert_eq!(machine.request(plan), QuitAction::ExitNow);
        assert_eq!(machine.state(), QuitState::Quitting);
    }

    #[test]
    fn an_archived_workspace_is_not_something_to_stop() {
        // Archived: removed, only its checkpoints kept. Nothing of it runs,
        // so quitting needs no confirmation because of it and it is not
        // named among the workspaces that would be stopped.
        let plan = QuitPlan::evaluate(&[station("old", EnvState::Archived)], &[], None, None);
        assert!(!plan.needs_confirmation);
        assert!(plan.running_envs.is_empty());
        let mixed = QuitPlan::evaluate(
            &[
                station("old", EnvState::Archived),
                station("dev", EnvState::Ready),
            ],
            &[],
            None,
            None,
        );
        assert!(mixed.needs_confirmation);
        assert_eq!(mixed.running_envs, vec!["dev"]);
        assert!(!mixed.message.contains("old"));
    }

    #[test]
    fn a_suspended_workspace_is_not_something_to_stop() {
        let suspended = |name: &str| EnvListItem {
            suspended: true,
            ..station(name, EnvState::Stopped)
        };
        let plan = QuitPlan::evaluate(&[suspended("later")], &[], None, None);
        assert!(!plan.needs_confirmation);
        let mixed = QuitPlan::evaluate(
            &[suspended("later"), station("dev", EnvState::Ready)],
            &[],
            None,
            None,
        );
        assert_eq!(mixed.running_envs, vec!["dev"]);
        assert!(!mixed.message.contains("later"), "{}", mixed.message);
        // While its memory is being written the machine still runs.
        let writing = EnvListItem {
            state: EnvState::Stopping,
            ..suspended("later")
        };
        let plan = QuitPlan::evaluate(&[writing], &[], None, None);
        assert_eq!(plan.running_envs, vec!["later"]);
    }

    fn install(name: &str, state: &str) -> InstallStatus {
        serde_json::from_value(json!({
            "name": name, "state": state, "created_at": "2026-12-01T00:00:00.000Z",
            "cpus": 2, "memory_mb": 4096, "disk_bytes": 1024,
            "disc": {"path": "/x/a.iso", "file": "a.iso", "bytes": 512, "sha256": "", "attached": true},
            "disks": [], "network": "none", "boots": 1,
            "started_at": "2026-12-01T00:00:00.000Z",
            "window": {
                "known": true, "as_of": "2026-12-01T00:00:00.000Z", "open": false,
                "fullscreen": false, "resizes": false, "current_width": 1280, "current_height": 800
            }
        }))
        .unwrap()
    }

    #[test]
    fn a_running_installation_is_named_before_its_power_is_cut() {
        let nothing = || QuitPlan::evaluate(&[], &[], None, None);
        let stopped = [install("old", "stopped")];
        assert_eq!(nothing().with_installs(&stopped, None), QuitPlan::direct());

        let mine = [
            install("deb", "running"),
            install("old", "stopped"),
            install("arch", "finishing"),
        ];
        let plan = nothing().with_installs(&mine, None);
        assert!(plan.needs_confirmation);
        assert_eq!(plan.running_installs, vec!["deb"]);
        assert_eq!(plan.finishing_installs, vec!["arch"]);
        assert!(plan.running_envs.is_empty(), "it is no workspace");
        assert!(plan.message.contains("deb") && plan.message.contains("power"));
        assert!(plan.message.contains("arch"));
        assert!(!plan.message.contains("old"), "{}", plan.message);

        // Beside a workspace, both are said.
        let both = QuitPlan::evaluate(&[station("dev", EnvState::Ready)], &[], None, None)
            .with_installs(&mine, None);
        assert_eq!(both.running_envs, vec!["dev"]);
        assert!(both.message.contains("dev") && both.message.contains("deb"));
    }

    #[test]
    fn not_knowing_the_installations_is_a_reason_to_ask() {
        let error = UiError::internal("install.list", "broken");
        let plan = QuitPlan::direct().with_installs(&[], Some(&error));
        assert!(plan.needs_confirmation);
        assert!(
            plan.message.contains("SYSEMBLE_INTERNAL"),
            "{}",
            plan.message
        );
    }

    #[test]
    fn running_workspaces_require_confirmation_and_are_named() {
        let plan = QuitPlan::evaluate(
            &[
                station("dev", EnvState::Ready),
                station("build-2", EnvState::Starting),
                station("parked", EnvState::Stopped),
            ],
            &[job("j0000000002", JobState::Running)],
            None,
            None,
        );
        assert!(plan.needs_confirmation);
        assert_eq!(plan.running_envs, vec!["dev", "build-2"]);
        assert_eq!(plan.running_jobs, vec!["j0000000002"]);
        assert!(plan.message.contains("dev"));
        assert!(plan.message.contains("build-2"));
        assert!(!plan.message.contains("parked"));
    }

    #[test]
    fn cancelling_keeps_the_app_running() {
        let plan = QuitPlan::evaluate(&[station("dev", EnvState::Ready)], &[], None, None);
        let mut machine = QuitMachine::default();
        assert!(matches!(machine.request(plan), QuitAction::Confirm(_)));
        assert_eq!(machine.state(), QuitState::Confirming);
        assert!(machine.cancel());
        assert_eq!(machine.state(), QuitState::Running);
        assert!(machine.plan().is_none());
        assert!(!machine.cancel(), "a second cancel is a no-op");
    }

    #[test]
    fn confirming_moves_to_quitting_and_cannot_be_cancelled() {
        let plan = QuitPlan::evaluate(&[station("dev", EnvState::Ready)], &[], None, None);
        let mut machine = QuitMachine::default();
        machine.request(plan);
        assert!(machine.confirm().is_some());
        assert_eq!(machine.state(), QuitState::Quitting);
        assert!(!machine.cancel());
        assert_eq!(
            machine.request(QuitPlan::direct()),
            QuitAction::AlreadyQuitting
        );
    }

    #[test]
    fn a_listing_error_is_conservative() {
        let error = UiError {
            method: "env.list".to_string(),
            code: "SYSEMBLE_NOT_READY".to_string(),
            message: "the runtime is restoring its inventory".to_string(),
            retryable: true,
            next: None,
        };
        let plan = QuitPlan::evaluate(&[], &[], Some(&error), None);
        assert!(plan.needs_confirmation);
        assert!(plan.message.contains("SYSEMBLE_NOT_READY"));
    }

    #[test]
    fn force_skips_the_confirmation() {
        let mut machine = QuitMachine::default();
        assert!(machine.force());
        assert_eq!(machine.state(), QuitState::Quitting);
        assert!(!machine.force());
    }
}
