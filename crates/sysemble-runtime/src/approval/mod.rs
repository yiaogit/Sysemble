//! Approval points (M4 contract Q4, design 0017).
//!
//! Three parts: the rules (`policy`), the request held in a job (`Held`),
//! and what lets a held request go or closes it. Where a request is stopped
//! and what runs once it is let go are in `server/dispatch.rs` and in the
//! supervisor; this module only knows the shapes and the rules.

pub mod policy;

use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sysemble_api::{ApprovalInfo, ApprovalState, Auth, Gate, THIS_COMPUTER};

use crate::oplog::{format_timestamp, params_sha256, parse_timestamp};

pub use policy::{PolicyState, PolicyStore};

/// A request held for the user's approval, kept in its job's record (design
/// 0017 §3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Held {
    pub gate: Gate,
    pub method: String,
    /// The request's parameters, after normalisation: the same object the
    /// operation record hashes.
    pub params: Value,
    pub session: String,
    pub cwd: String,
    pub agent: String,
    /// One sentence in the tool's words; never the parameters themselves.
    pub summary: String,
    pub requested_at: String,
    pub expires_at: String,
    /// The digest of what the request names and the user is asked about: a
    /// file its parameters only point at (design 0029 §3). What runs once it
    /// is approved must still be this.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub about: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision: Option<HeldDecision>,
}

/// Who closed or let go a held request, and how.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DecidedBy {
    User,
    Expiry,
    Agent,
    WorkspaceRemoved,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeldDecision {
    pub by: DecidedBy,
    /// `approve` or `deny` for the user; `deny` for an expiry; `withdraw`
    /// otherwise.
    pub decision: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth: Option<Auth>,
    pub at: String,
}

impl HeldDecision {
    pub fn by_user(
        decision: sysemble_api::Decision,
        note: Option<String>,
        auth: Option<Auth>,
    ) -> Self {
        HeldDecision {
            by: DecidedBy::User,
            decision: match decision {
                sysemble_api::Decision::Approve => "approve",
                sysemble_api::Decision::Deny => "deny",
            }
            .to_string(),
            note,
            auth,
            at: crate::oplog::now_timestamp(),
        }
    }

    pub fn expired() -> Self {
        HeldDecision {
            by: DecidedBy::Expiry,
            decision: "deny".to_string(),
            note: Some("expired".to_string()),
            auth: None,
            at: crate::oplog::now_timestamp(),
        }
    }

    pub fn withdrawn(by: DecidedBy) -> Self {
        HeldDecision {
            by,
            decision: "withdraw".to_string(),
            note: None,
            auth: None,
            at: crate::oplog::now_timestamp(),
        }
    }
}

impl Held {
    pub fn new(
        gate: Gate,
        method: &str,
        params: Value,
        client: &sysemble_api::Client,
        summary: String,
        timeout_s: u64,
    ) -> Self {
        let now = SystemTime::now();
        Held {
            gate,
            method: method.to_string(),
            params,
            session: client.session.clone(),
            cwd: client.cwd.clone(),
            agent: client.agent.clone(),
            summary,
            requested_at: format_timestamp(now),
            expires_at: format_timestamp(now + Duration::from_secs(timeout_s)),
            about: None,
            decision: None,
        }
    }

    /// The request is about the thing with this digest.
    pub fn about(mut self, digest: Option<String>) -> Self {
        self.about = digest;
        self
    }

    /// The same request as `other` (Q4 item 5): method and parameters, and
    /// what they point at.
    pub fn same_request(&self, other: &Held) -> bool {
        self.method == other.method
            && self.about == other.about
            && params_sha256(&self.params) == params_sha256(&other.params)
    }

    /// Whether its time is up at `now_ms` (epoch milliseconds).
    pub fn expired_at(&self, now_ms: i64) -> bool {
        parse_timestamp(&self.expires_at).is_some_and(|expires| now_ms >= expires)
    }

    /// How `approval.list` shows it.
    pub fn info(&self, job: &str, env: Option<String>, state: &str) -> ApprovalInfo {
        let decided = self.decision.as_ref();
        let state = match (state, decided.map(|decision| decision.by)) {
            ("awaiting_approval", _) => ApprovalState::Waiting,
            (_, Some(DecidedBy::User)) if decided.is_some_and(|d| d.decision == "approve") => {
                ApprovalState::Approved
            }
            (_, Some(DecidedBy::User)) => ApprovalState::Denied,
            (_, Some(DecidedBy::Expiry)) => ApprovalState::Expired,
            _ => ApprovalState::Withdrawn,
        };
        ApprovalInfo {
            job: job.to_string(),
            gate: self.gate,
            method: self.method.clone(),
            env,
            summary: self.summary.clone(),
            requested_at: self.requested_at.clone(),
            expires_at: self.expires_at.clone(),
            state,
            decided_at: decided.map(|decision| decision.at.clone()),
            note: decided.and_then(|decision| decision.note.clone()),
            auth: decided.and_then(|decision| decision.auth),
        }
    }
}

/// The one sentence for each gate (design 0017 §3): what the agent wanted,
/// without its parameters.
pub fn summary_of(gate: Gate, env: Option<&str>) -> String {
    let env = env.unwrap_or("?");
    match gate {
        Gate::Rm => format!("remove workspace {env} entirely"),
        Gate::Network => format!("start workspace {env} with its network on"),
        Gate::Credential => format!("attach a credential to workspace {env}"),
        Gate::Waiver => format!("waive a deviation from a baseline (workspace {env})"),
        Gate::Release => format!("sign a release statement (workspace {env})"),
        Gate::EvidenceSign => "sign an exported evidence bundle".to_string(),
        Gate::Forward => format!("open a port of {THIS_COMPUTER} into workspace {env}"),
    }
}

/// `SYSEMBLE_APPROVAL_REQUIRED` for a held request (Q4 item 4).
pub fn approval_required(job: &str, gate: Gate) -> sysemble_api::ApiError {
    sysemble_api::ApiError::new(
        sysemble_api::ErrorCode::SysembleApprovalRequired,
        format!(
            "this needs the user's approval first (gate `{}`); the request waits as job {job}",
            gate.as_str()
        ),
    )
    .with_next(format!("sysemble job wait {job}"))
    .with_details(serde_json::json!({"job": job, "gate": gate.as_str()}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn client() -> sysemble_api::Client {
        sysemble_api::Client::new("0.0.1", "s-1", "agent", "/tmp")
    }

    #[test]
    fn the_same_request_is_the_same_method_and_parameters() {
        let one = Held::new(
            Gate::Rm,
            "env.rm",
            json!({"env": "dev"}),
            &client(),
            "x".into(),
            60,
        );
        let two = Held::new(
            Gate::Rm,
            "env.rm",
            json!({"env": "dev"}),
            &client(),
            "y".into(),
            60,
        );
        let other = Held::new(
            Gate::Rm,
            "env.rm",
            json!({"env": "exp"}),
            &client(),
            "x".into(),
            60,
        );
        assert!(one.same_request(&two));
        assert!(!one.same_request(&other));
    }

    #[test]
    fn it_expires_at_its_time() {
        let held = Held::new(
            Gate::Network,
            "env.up",
            json!({}),
            &client(),
            "x".into(),
            3600,
        );
        let expires = parse_timestamp(&held.expires_at).unwrap();
        assert!(!held.expired_at(expires - 1));
        assert!(held.expired_at(expires));
    }

    #[test]
    fn the_list_names_each_ending() {
        let mut held = Held::new(Gate::Rm, "env.rm", json!({}), &client(), "x".into(), 60);
        assert_eq!(
            held.info("j1", None, "awaiting_approval").state,
            ApprovalState::Waiting
        );
        for (by, decision, state) in [
            (DecidedBy::User, "approve", ApprovalState::Approved),
            (DecidedBy::User, "deny", ApprovalState::Denied),
            (DecidedBy::Expiry, "deny", ApprovalState::Expired),
            (DecidedBy::Agent, "withdraw", ApprovalState::Withdrawn),
            (
                DecidedBy::WorkspaceRemoved,
                "withdraw",
                ApprovalState::Withdrawn,
            ),
        ] {
            held.decision = Some(HeldDecision {
                by,
                decision: decision.to_string(),
                note: None,
                auth: None,
                at: "2026-12-07T00:00:00.000Z".to_string(),
            });
            assert_eq!(
                held.info("j1", None, "failed").state,
                state,
                "{by:?} {decision}"
            );
        }
    }

    #[test]
    fn approval_required_carries_the_job_and_the_gate() {
        let error = approval_required("j7", Gate::Network).into_body();
        assert_eq!(
            error.code,
            sysemble_api::ErrorCode::SysembleApprovalRequired
        );
        assert_eq!(error.details, Some(json!({"job": "j7", "gate": "network"})));
        assert_eq!(error.next.as_deref(), Some("sysemble job wait j7"));
    }
}
