//! System notifications (M4 contract Q9 item 8, design 0020 §9).
//!
//! The host watches two things: requests that wait for the user's approval
//! and background jobs that failed. Each new one becomes one sentence, with
//! no parameters in it; several at once become one sentence with a count.
//! What is already there when the app starts is not announced, and nothing
//! is announced twice. A held request that ends in a "no" (the user denied
//! it, or nobody answered in time) leaves a failed job behind; that is not a
//! failure to announce: the request was announced when it came, and the
//! "no" is the user's own or the rule they set.
//!
//! This module decides *what* to say. Saying it is [`Deliver`]'s business:
//! the macOS shell posts through the system's notification centre, a test
//! keeps the sentences.
//!
//! The two switches live in the app's own file, `<home>/app/notices.json`.
//! Unlike the approval rules they are not checked against the record: a
//! process that rewrote the file could only make the user hear less, never
//! let anything run without approval, and the requests still wait on the
//! Pending page and in the menu bar.

use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::json;
use sysemble_api::{
    ApprovalInfo, ApprovalListResult, ApprovalState, Gate, JobListResult, JobState, JobSummary,
};

use super::dashboard::InProcessCaller;

/// The two switches in Settings. Both are on unless the user turned one off.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NoticeSettings {
    /// A request waits for the user's approval.
    pub approvals: bool,
    /// A background job failed.
    pub failures: bool,
}

impl Default for NoticeSettings {
    fn default() -> Self {
        Self {
            approvals: true,
            failures: true,
        }
    }
}

pub fn settings_path(home: &Path) -> PathBuf {
    home.join("app/notices.json")
}

/// The switches as saved; a missing or unreadable file means both on.
pub fn load_settings(home: &Path) -> NoticeSettings {
    fs::read(settings_path(home))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

/// Save the switches: a whole new file put in place, never a half-written one.
pub fn save_settings(home: &Path, settings: NoticeSettings) -> io::Result<()> {
    let path = settings_path(home);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let temporary = path.with_extension("json.tmp");
    let text = serde_json::to_vec_pretty(&settings).map_err(io::Error::other)?;
    let written = (|| -> io::Result<()> {
        fs::write(&temporary, text)?;
        fs::rename(&temporary, &path)
    })();
    if written.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    written
}

/// One thing to tell the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Notice {
    /// One new request waits for approval.
    Approval { gate: Gate, env: Option<String> },
    /// One new request to start a target that reaches out: the network gate
    /// holds it, but it is not about the workspace's own network.
    Outbound { env: Option<String> },
    /// Several new requests at once.
    Approvals(usize),
    /// One background job failed.
    Failed { env: Option<String> },
    /// Several failed at once.
    Failures(usize),
}

/// The language of the sentences; the shell passes the one its menus use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tongue {
    Zh,
    En,
}

/// The machine the app runs on, as its user calls it.
const HOST: (&str, &str) = if cfg!(target_os = "macos") {
    ("这台 Mac ", "this Mac")
} else {
    ("这台电脑", "this computer")
};

/// The one sentence a notice says. Workspace names are the only words that
/// come from outside, and they are names the runtime accepted.
pub fn sentence(notice: &Notice, tongue: Tongue) -> String {
    let zh = tongue == Tongue::Zh;
    let place = |env: &Option<String>| match (env, zh) {
        (Some(env), _) => env.clone(),
        (None, true) => "一个工位".to_string(),
        (None, false) => "a workspace".to_string(),
    };
    match notice {
        Notice::Approval { gate, env } => match (gate, zh) {
            (Gate::Network, true) => format!("{} 想通网，等你批准", place(env)),
            (Gate::Network, false) => {
                format!(
                    "{} wants the network; waiting for your approval",
                    place(env)
                )
            }
            (Gate::Rm, true) => format!("agent 想删掉 {}，等你批准", place(env)),
            (Gate::Rm, false) => format!(
                "The agent wants to remove {}; waiting for your approval",
                place(env)
            ),
            (Gate::Credential, true) => format!("agent 想给 {} 挂上凭据，等你批准", place(env)),
            (Gate::Credential, false) => format!(
                "The agent wants to attach a credential to {}; waiting for your approval",
                place(env)
            ),
            (Gate::Waiver, true) => "agent 想豁免基线的偏离，等你批准".to_string(),
            (Gate::Waiver, false) => {
                "The agent wants to waive baseline deviations; waiting for your approval"
                    .to_string()
            }
            (Gate::Release, true) => "agent 想签一份发布声明，等你批准".to_string(),
            (Gate::Release, false) => {
                "The agent wants to sign a release statement; waiting for your approval".to_string()
            }
            // The person may be the one who asked.
            (Gate::EvidenceSign, true) => "有一个证据包等你批准签名".to_string(),
            (Gate::EvidenceSign, false) => {
                "An evidence bundle is waiting for your approval to be signed".to_string()
            }
            (Gate::Forward, true) => format!(
                "agent 想把 {} 的一个端口开到{}上，等你批准",
                place(env),
                HOST.0
            ),
            (Gate::Forward, false) => format!(
                "The agent wants to open a port of {} on {}; waiting for your approval",
                place(env),
                HOST.1
            ),
        },
        Notice::Outbound { env } if zh => {
            format!("{} 里的一台被测机想访问外网，等你批准", place(env))
        }
        Notice::Outbound { env } => format!(
            "A target of {} wants to reach the internet; waiting for your approval",
            place(env)
        ),
        Notice::Approvals(count) if zh => format!("有 {count} 件事等你批准"),
        Notice::Approvals(count) => format!("{count} requests are waiting for your approval"),
        Notice::Failed { env: Some(env) } if zh => format!("{env} 上的一个任务失败了"),
        Notice::Failed { env: Some(env) } => format!("A job on {env} failed"),
        Notice::Failed { env: None } if zh => "一个后台任务失败了".to_string(),
        Notice::Failed { env: None } => "A background job failed".to_string(),
        Notice::Failures(count) if zh => format!("{count} 个任务失败了"),
        Notice::Failures(count) => format!("{count} jobs failed"),
    }
}

/// A short word for the app's log: which kind of notice, never its text.
pub fn kind(notice: &Notice) -> String {
    match notice {
        Notice::Approval { gate, .. } => format!("approval {}", gate.as_str()),
        Notice::Outbound { .. } => "approval outbound".to_string(),
        Notice::Approvals(count) => format!("approvals {count}"),
        Notice::Failed { .. } => "failed".to_string(),
        Notice::Failures(count) => format!("failures {count}"),
    }
}

/// What the host has already seen. The first good look at each list only
/// remembers what is there; later looks announce what is new.
#[derive(Debug, Default)]
pub struct Watcher {
    approvals: Option<HashSet<String>>,
    failed: Option<HashSet<String>>,
}

impl Watcher {
    pub fn new() -> Self {
        Self::default()
    }

    /// Compare one look with the last. `None` for a list that could not be
    /// read this time: it is neither announced nor forgotten. A switch that
    /// is off still updates what has been seen, so turning it on later does
    /// not bring back old news. `decided` is the list of held requests that
    /// have ended; without it a failed job cannot be told apart from a
    /// denied request, so the jobs count as not read this time.
    pub fn observe(
        &mut self,
        waiting: Option<&[ApprovalInfo]>,
        jobs: Option<&[JobSummary]>,
        decided: Option<&[ApprovalInfo]>,
        settings: NoticeSettings,
    ) -> Vec<Notice> {
        let mut notices = Vec::new();
        if let Some(waiting) = waiting {
            let now: HashSet<String> = waiting.iter().map(|item| item.job.clone()).collect();
            if let Some(seen) = &self.approvals {
                let new: Vec<&ApprovalInfo> = waiting
                    .iter()
                    .filter(|item| !seen.contains(&item.job))
                    .collect();
                if settings.approvals {
                    match new.as_slice() {
                        [] => {}
                        [one] if one.method == "target.up" => notices.push(Notice::Outbound {
                            env: one.env.clone(),
                        }),
                        [one] => notices.push(Notice::Approval {
                            gate: one.gate,
                            env: one.env.clone(),
                        }),
                        many => notices.push(Notice::Approvals(many.len())),
                    }
                }
            }
            // A request leaves the waiting list for good, so only what still
            // waits needs remembering.
            self.approvals = Some(now);
        }
        if let (Some(jobs), Some(decided)) = (jobs, decided) {
            let said_no: HashSet<&str> = decided
                .iter()
                .filter(|item| matches!(item.state, ApprovalState::Denied | ApprovalState::Expired))
                .map(|item| item.job.as_str())
                .collect();
            let failed: Vec<&JobSummary> = jobs
                .iter()
                .filter(|job| job.state == JobState::Failed && !said_no.contains(job.job.as_str()))
                .collect();
            let now: HashSet<String> = failed.iter().map(|job| job.job.clone()).collect();
            if let Some(seen) = &self.failed {
                let new: Vec<&&JobSummary> = failed
                    .iter()
                    .filter(|job| !seen.contains(&job.job))
                    .collect();
                if settings.failures {
                    match new.as_slice() {
                        [] => {}
                        [one] => notices.push(Notice::Failed {
                            env: one.env.clone(),
                        }),
                        many => notices.push(Notice::Failures(many.len())),
                    }
                }
            }
            // A failed job stays failed; one the store let go of cannot come
            // back, so what is no longer listed is dropped.
            self.failed = Some(now);
        }
        notices
    }

    /// One look through the runtime, as the shell's timer does it.
    pub fn look(&mut self, caller: &dyn InProcessCaller, settings: NoticeSettings) -> Vec<Notice> {
        let waiting = caller
            .call_in_process("approval.list", json!({"state": "waiting"}))
            .ok()
            .and_then(|value| serde_json::from_value::<ApprovalListResult>(value).ok())
            .map(|list| list.approvals);
        let jobs = caller
            .call_in_process("job.list", json!({}))
            .ok()
            .and_then(|value| serde_json::from_value::<JobListResult>(value).ok())
            .map(|list| list.jobs);
        let decided = caller
            .call_in_process(
                "approval.list",
                json!({"state": "decided", "limit": super::dashboard::DECIDED_MAX}),
            )
            .ok()
            .and_then(|value| serde_json::from_value::<ApprovalListResult>(value).ok())
            .map(|list| list.approvals);
        self.observe(
            waiting.as_deref(),
            jobs.as_deref(),
            decided.as_deref(),
            settings,
        )
    }
}

/// Saying a sentence to the user. The title is always the app's name.
pub trait Deliver: Send + Sync {
    fn deliver(&self, body: &str);
}

/// For hosts with no notification centre (and the Ubuntu CI build).
pub struct Silent;

impl Deliver for Silent {
    fn deliver(&self, _body: &str) {}
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use sysemble_api::{ApiError, ApprovalState, ErrorCode};

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let path =
                std::env::temp_dir().join(format!("sysemble-notices-{}-{tag}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn approval(job: &str, gate: Gate, env: Option<&str>) -> ApprovalInfo {
        ApprovalInfo {
            job: job.to_string(),
            gate,
            method: "env.up".to_string(),
            env: env.map(str::to_string),
            summary: "s".to_string(),
            requested_at: "2026-12-07T00:00:00Z".to_string(),
            expires_at: "2026-12-08T00:00:00Z".to_string(),
            state: ApprovalState::Waiting,
            decided_at: None,
            note: None,
            auth: None,
        }
    }

    fn job(id: &str, state: JobState, env: Option<&str>) -> JobSummary {
        JobSummary {
            job: id.to_string(),
            kind: "env.exec --detach".to_string(),
            state,
            env: env.map(str::to_string),
            created_at: "2026-12-07T00:00:00Z".to_string(),
        }
    }

    const ON: NoticeSettings = NoticeSettings {
        approvals: true,
        failures: true,
    };

    #[test]
    fn a_port_is_opened_on_the_machine_the_user_has() {
        let notice = Notice::Approval {
            gate: Gate::Forward,
            env: Some("dev".to_string()),
        };
        let (zh, en) = if cfg!(target_os = "macos") {
            ("开到这台 Mac 上，", "on this Mac;")
        } else {
            ("开到这台电脑上，", "on this computer;")
        };
        assert!(sentence(&notice, Tongue::Zh).contains(zh));
        assert!(sentence(&notice, Tongue::En).contains(en));
    }

    #[test]
    fn what_is_there_at_start_is_not_announced() {
        let mut watcher = Watcher::new();
        let waiting = [approval("j1", Gate::Network, Some("dev"))];
        let jobs = [job("j2", JobState::Failed, Some("dev"))];
        assert!(watcher
            .observe(Some(&waiting), Some(&jobs), Some(&[]), ON)
            .is_empty());
        // The same again is still nothing new.
        assert!(watcher
            .observe(Some(&waiting), Some(&jobs), Some(&[]), ON)
            .is_empty());
    }

    #[test]
    fn a_target_that_wants_to_reach_out_is_not_said_to_be_the_workspace() {
        let mut watcher = Watcher::new();
        watcher.observe(Some(&[]), Some(&[]), Some(&[]), ON);
        let one = [ApprovalInfo {
            method: "target.up".to_string(),
            ..approval("j1", Gate::Network, Some("dev"))
        }];
        assert_eq!(
            watcher.observe(Some(&one), Some(&[]), Some(&[]), ON),
            vec![Notice::Outbound {
                env: Some("dev".to_string())
            }]
        );
    }

    #[test]
    fn one_new_request_is_named_and_several_are_counted() {
        let mut watcher = Watcher::new();
        watcher.observe(Some(&[]), Some(&[]), Some(&[]), ON);
        let one = [approval("j1", Gate::Network, Some("dev"))];
        assert_eq!(
            watcher.observe(Some(&one), Some(&[]), Some(&[]), ON),
            vec![Notice::Approval {
                gate: Gate::Network,
                env: Some("dev".to_string())
            }]
        );
        let three = [
            approval("j1", Gate::Network, Some("dev")),
            approval("j3", Gate::Rm, Some("old")),
            approval("j4", Gate::Waiver, None),
        ];
        assert_eq!(
            watcher.observe(Some(&three), Some(&[]), Some(&[]), ON),
            vec![Notice::Approvals(2)]
        );
    }

    #[test]
    fn a_job_is_announced_once_when_it_fails() {
        let mut watcher = Watcher::new();
        watcher.observe(
            Some(&[]),
            Some(&[job("j1", JobState::Running, Some("dev"))]),
            Some(&[]),
            ON,
        );
        let failed = [job("j1", JobState::Failed, Some("dev"))];
        assert_eq!(
            watcher.observe(Some(&[]), Some(&failed), Some(&[]), ON),
            vec![Notice::Failed {
                env: Some("dev".to_string())
            }]
        );
        assert!(watcher
            .observe(Some(&[]), Some(&failed), Some(&[]), ON)
            .is_empty());
        // Cancelled and interrupted are not failures.
        let others = [
            job("j1", JobState::Failed, Some("dev")),
            job("j5", JobState::Cancelled, None),
            job("j6", JobState::Interrupted, None),
            job("j7", JobState::Failed, None),
            job("j8", JobState::Failed, None),
        ];
        assert_eq!(
            watcher.observe(Some(&[]), Some(&others), Some(&[]), ON),
            vec![Notice::Failures(2)]
        );
    }

    #[test]
    fn a_list_that_cannot_be_read_is_neither_announced_nor_forgotten() {
        let mut watcher = Watcher::new();
        watcher.observe(Some(&[]), Some(&[]), Some(&[]), ON);
        let one = [approval("j1", Gate::Rm, Some("dev"))];
        // The approval list fails this time; the job list is fine.
        assert!(watcher.observe(None, Some(&[]), Some(&[]), ON).is_empty());
        // Next time it is new, and announced.
        assert_eq!(watcher.observe(Some(&one), None, Some(&[]), ON).len(), 1);
        // A list never read yet does not count as empty: the first look at
        // jobs after a failed start only remembers.
        let mut late = Watcher::new();
        late.observe(Some(&[]), None, Some(&[]), ON);
        let failed = [job("j2", JobState::Failed, None)];
        assert!(late
            .observe(Some(&[]), Some(&failed), Some(&[]), ON)
            .is_empty());
    }

    #[test]
    fn a_switch_that_is_off_still_remembers() {
        let mut watcher = Watcher::new();
        watcher.observe(Some(&[]), Some(&[]), Some(&[]), ON);
        let off = NoticeSettings {
            approvals: false,
            failures: false,
        };
        let one = [approval("j1", Gate::Network, Some("dev"))];
        let failed = [job("j2", JobState::Failed, None)];
        assert!(watcher
            .observe(Some(&one), Some(&failed), Some(&[]), off)
            .is_empty());
        // Turned back on: the old news stays old.
        assert!(watcher
            .observe(Some(&one), Some(&failed), Some(&[]), ON)
            .is_empty());
        // Only one switch off: the other still speaks.
        let only_failures = NoticeSettings {
            approvals: false,
            failures: true,
        };
        let more = [
            approval("j1", Gate::Network, Some("dev")),
            approval("j9", Gate::Rm, None),
        ];
        let more_failed = [
            job("j2", JobState::Failed, None),
            job("j3", JobState::Failed, None),
        ];
        assert_eq!(
            watcher.observe(Some(&more), Some(&more_failed), Some(&[]), only_failures),
            vec![Notice::Failed { env: None }]
        );
    }

    #[test]
    fn every_sentence_is_one_line_without_parameters() {
        let notices = [
            Notice::Approval {
                gate: Gate::Network,
                env: Some("dev".to_string()),
            },
            Notice::Approval {
                gate: Gate::Rm,
                env: None,
            },
            Notice::Approval {
                gate: Gate::Credential,
                env: Some("dev".to_string()),
            },
            Notice::Approval {
                gate: Gate::Waiver,
                env: None,
            },
            Notice::Approval {
                gate: Gate::Release,
                env: None,
            },
            Notice::Approvals(3),
            Notice::Approval {
                gate: Gate::Forward,
                env: Some("dev".to_string()),
            },
            Notice::Outbound {
                env: Some("dev".to_string()),
            },
            Notice::Failed {
                env: Some("dev".to_string()),
            },
            Notice::Failed { env: None },
            Notice::Failures(2),
        ];
        for tongue in [Tongue::Zh, Tongue::En] {
            let mut seen = HashSet::new();
            for notice in &notices {
                let text = sentence(notice, tongue);
                assert!(!text.is_empty() && !text.contains('\n'), "{text}");
                assert!(!text.contains("--") && !text.contains('{'), "{text}");
                assert!(
                    seen.insert(text.clone()),
                    "two notices say the same: {text}"
                );
            }
        }
        assert_eq!(sentence(&notices[0], Tongue::Zh), "dev 想通网，等你批准");
        assert_eq!(
            sentence(&notices[5], Tongue::En),
            "3 requests are waiting for your approval"
        );
    }

    #[test]
    fn settings_default_to_on_and_survive_a_round_trip() {
        let home = std::env::temp_dir().join(format!(
            "sysemble-notices-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        assert_eq!(load_settings(&home), NoticeSettings::default());
        let off = NoticeSettings {
            approvals: false,
            failures: true,
        };
        save_settings(&home, off).unwrap();
        assert_eq!(load_settings(&home), off);
        assert!(!settings_path(&home).with_extension("json.tmp").exists());
        // A file that is not ours reads as the defaults.
        fs::write(settings_path(&home), b"{\"approvals\": 0}").unwrap();
        assert_eq!(load_settings(&home), NoticeSettings::default());
        fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn a_failed_settings_write_leaves_no_temporary_file() {
        let home = TempDir::new("write-failure");
        let target = settings_path(&home.0);
        let temporary = target.with_extension("json.tmp");
        fs::create_dir_all(target.parent().unwrap()).unwrap();

        fs::create_dir(&temporary).unwrap();
        assert!(save_settings(&home.0, NoticeSettings::default()).is_err());
        assert!(temporary.is_dir(), "the pre-existing blocker was removed");
        assert!(!target.exists());

        fs::remove_dir(&temporary).unwrap();
        fs::create_dir(&target).unwrap();
        assert!(save_settings(&home.0, NoticeSettings::default()).is_err());
        assert!(target.is_dir());
        assert!(
            !temporary.exists(),
            "temporary settings file was left behind"
        );
    }

    struct Fake {
        approvals: Mutex<Result<serde_json::Value, ApiError>>,
        decided: Mutex<Result<serde_json::Value, ApiError>>,
        jobs: Mutex<Result<serde_json::Value, ApiError>>,
    }

    impl InProcessCaller for Fake {
        fn call_in_process(
            &self,
            method: &str,
            params: serde_json::Value,
        ) -> Result<serde_json::Value, ApiError> {
            match (method, params["state"].as_str()) {
                ("approval.list", Some("waiting")) => self.approvals.lock().unwrap().clone(),
                ("approval.list", Some("decided")) => self.decided.lock().unwrap().clone(),
                ("job.list", _) => self.jobs.lock().unwrap().clone(),
                (other, state) => panic!("unexpected {other} {state:?}"),
            }
        }
    }

    #[test]
    fn a_look_reads_both_lists_through_the_runtime() {
        let fake = Fake {
            approvals: Mutex::new(Ok(json!({"approvals": []}))),
            decided: Mutex::new(Ok(json!({"approvals": []}))),
            jobs: Mutex::new(Err(ApiError::new(ErrorCode::SysembleInternal, "down"))),
        };
        let mut watcher = Watcher::new();
        assert!(watcher.look(&fake, ON).is_empty());
        *fake.approvals.lock().unwrap() = Ok(json!({"approvals": [
            serde_json::to_value(approval("j1", Gate::Network, Some("dev"))).unwrap()
        ]}));
        *fake.jobs.lock().unwrap() =
            Ok(json!({"jobs": [serde_json::to_value(job("j2", JobState::Failed, None)).unwrap()]}));
        // The approval is new; the failed job is the first good look at jobs.
        assert_eq!(
            watcher.look(&fake, ON),
            vec![Notice::Approval {
                gate: Gate::Network,
                env: Some("dev".to_string())
            }]
        );
    }

    fn ended(id: &str, state: ApprovalState) -> ApprovalInfo {
        ApprovalInfo {
            state,
            decided_at: Some("2026-12-07T00:01:00Z".to_string()),
            ..approval(id, Gate::Network, Some("dev"))
        }
    }

    #[test]
    fn a_request_that_ended_in_a_no_is_not_announced_as_a_failure() {
        let mut watcher = Watcher::new();
        let held = [
            job("j1", JobState::AwaitingApproval, Some("dev")),
            job("j2", JobState::AwaitingApproval, Some("dev")),
            job("j3", JobState::AwaitingApproval, Some("dev")),
        ];
        watcher.observe(Some(&[]), Some(&held), Some(&[]), ON);
        // The user denied j1, nobody answered j2 in time, j3 was approved
        // and then failed while it ran: only j3 is a failure.
        let jobs = [
            job("j1", JobState::Failed, Some("dev")),
            job("j2", JobState::Failed, Some("dev")),
            job("j3", JobState::Failed, Some("dev")),
        ];
        let decided = [
            ended("j1", ApprovalState::Denied),
            ended("j2", ApprovalState::Expired),
            ended("j3", ApprovalState::Approved),
        ];
        assert_eq!(
            watcher.observe(Some(&[]), Some(&jobs), Some(&decided), ON),
            vec![Notice::Failed {
                env: Some("dev".to_string())
            }]
        );
        assert!(watcher
            .observe(Some(&[]), Some(&jobs), Some(&decided), ON)
            .is_empty());
    }

    #[test]
    fn without_the_ended_requests_the_jobs_count_as_not_read() {
        let mut watcher = Watcher::new();
        watcher.observe(Some(&[]), Some(&[]), Some(&[]), ON);
        let jobs = [job("j1", JobState::Failed, Some("dev"))];
        // The ended requests cannot be read: j1 might be a denial, so it is
        // neither announced nor remembered.
        assert!(watcher.observe(Some(&[]), Some(&jobs), None, ON).is_empty());
        // Read again: it was a real failure, and it is new.
        assert_eq!(
            watcher.observe(Some(&[]), Some(&jobs), Some(&[]), ON),
            vec![Notice::Failed {
                env: Some("dev".to_string())
            }]
        );
        // And had it been a denial, it would never be announced.
        let mut other = Watcher::new();
        other.observe(Some(&[]), Some(&[]), Some(&[]), ON);
        assert!(other.observe(Some(&[]), Some(&jobs), None, ON).is_empty());
        let denied = [ended("j1", ApprovalState::Denied)];
        assert!(other
            .observe(Some(&[]), Some(&jobs), Some(&denied), ON)
            .is_empty());
    }

    #[test]
    fn a_look_asks_for_the_ended_requests_and_leaves_a_denial_unsaid() {
        let fake = Fake {
            approvals: Mutex::new(Ok(json!({"approvals": []}))),
            decided: Mutex::new(Ok(json!({"approvals": []}))),
            jobs: Mutex::new(Ok(json!({"jobs": []}))),
        };
        let mut watcher = Watcher::new();
        assert!(watcher.look(&fake, ON).is_empty());
        *fake.jobs.lock().unwrap() = Ok(json!({"jobs": [
            serde_json::to_value(job("j1", JobState::Failed, Some("dev"))).unwrap()
        ]}));
        *fake.decided.lock().unwrap() = Ok(json!({"approvals": [
            serde_json::to_value(ended("j1", ApprovalState::Denied)).unwrap()
        ]}));
        assert!(watcher.look(&fake, ON).is_empty());
        // The ended requests cannot be read: still nothing said.
        *fake.decided.lock().unwrap() = Err(ApiError::new(ErrorCode::SysembleInternal, "down"));
        assert!(watcher.look(&fake, ON).is_empty());
    }
}
