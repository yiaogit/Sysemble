//! Requests for the user to confirm a node (M4 contract Q5, design 0006
//! D6-4, D6-5): one file per request under `<home>/reviews/`.
//!
//! The agent asks (`review.request`); only the user decides
//! (`review.decide`, from the app). A node may be asked about more than
//! once; the latest request is the node's mark. A node that has a decided
//! request is kept like one evidence refers to (Q5 item 4).

pub mod pack;
pub mod rules;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use sysemble_api::{
    ApiError, ErrorCode, NodeRef, NodeReview, ReviewDecision, ReviewFilter, ReviewInfo, ReviewState,
};

use crate::oplog::now_timestamp;
use crate::supervisor::write_json_atomic;

/// One request, as kept on disk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewRecord {
    pub review: String,
    pub env: String,
    pub node: String,
    pub session: String,
    pub requested_at: String,
    #[serde(default)]
    pub agent_note: Option<String>,
    pub state: ReviewState,
    #[serde(default)]
    pub decided_at: Option<String>,
    #[serde(default)]
    pub note: Option<String>,
    /// The decisions made before the one above, oldest first (Q5 item 2:
    /// every decision stays on record; the last one stands).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub earlier: Vec<EarlierDecision>,
}

/// A decision later replaced by another.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EarlierDecision {
    pub state: ReviewState,
    pub decided_at: String,
    #[serde(default)]
    pub note: Option<String>,
}

impl ReviewRecord {
    pub fn info(&self) -> ReviewInfo {
        ReviewInfo {
            review: self.review.clone(),
            env: self.env.clone(),
            node: self.node.clone(),
            requested_at: self.requested_at.clone(),
            agent_note: self.agent_note.clone(),
            state: self.state,
            decided_at: self.decided_at.clone(),
            note: self.note.clone(),
        }
    }

    pub fn mark(&self) -> NodeReview {
        NodeReview {
            review: self.review.clone(),
            state: self.state,
            note: self.note.clone(),
            decided_at: self.decided_at.clone(),
        }
    }

    fn number(&self) -> u64 {
        self.review
            .strip_prefix('r')
            .and_then(|digits| digits.parse().ok())
            .unwrap_or(0)
    }
}

/// The requests of one home.
pub struct ReviewStore {
    dir: PathBuf,
    lock: Mutex<()>,
}

impl ReviewStore {
    pub fn new(home: &Path) -> Self {
        ReviewStore {
            dir: home.join("reviews"),
            lock: Mutex::new(()),
        }
    }

    /// Every request, oldest first. A file that cannot be read is skipped:
    /// the queue is a convenience, not a record anything rests on (the
    /// decisions are in the operation record).
    pub fn all(&self) -> Vec<ReviewRecord> {
        let Ok(entries) = fs::read_dir(&self.dir) else {
            return Vec::new();
        };
        let mut all: Vec<ReviewRecord> = entries
            .filter_map(Result::ok)
            .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "json"))
            .filter_map(|entry| fs::read(entry.path()).ok())
            .filter_map(|bytes| serde_json::from_slice(&bytes).ok())
            .collect();
        all.sort_by_key(ReviewRecord::number);
        all
    }

    /// Ask the user about `node` of `env`. An undecided request for the same
    /// node is given back instead of a second one (Q5 item 1).
    pub fn request(
        &self,
        env: &str,
        node: &str,
        session: &str,
        agent_note: Option<String>,
    ) -> Result<ReviewRecord, ApiError> {
        let _guard = self.lock.lock().unwrap_or_else(|p| p.into_inner());
        let all = self.all();
        if let Some(waiting) = all.iter().find(|record| {
            record.env == env && record.node == node && record.state == ReviewState::Waiting
        }) {
            return Ok(waiting.clone());
        }
        let next = all.iter().map(ReviewRecord::number).max().unwrap_or(0) + 1;
        let record = ReviewRecord {
            review: format!("r{next}"),
            env: env.to_string(),
            node: node.to_string(),
            session: session.to_string(),
            requested_at: now_timestamp(),
            agent_note,
            state: ReviewState::Waiting,
            decided_at: None,
            note: None,
            earlier: Vec::new(),
        };
        self.write(&record)?;
        Ok(record)
    }

    /// The user's decision (Q5 item 2). A decided request can be decided
    /// again; the last decision stands.
    pub fn decide(
        &self,
        review: &str,
        decision: ReviewDecision,
        note: Option<String>,
    ) -> Result<ReviewRecord, ApiError> {
        let _guard = self.lock.lock().unwrap_or_else(|p| p.into_inner());
        let mut record = self
            .all()
            .into_iter()
            .find(|record| record.review == review)
            .ok_or_else(|| {
                ApiError::new(
                    ErrorCode::SysembleNotFound,
                    format!("no request for confirmation `{review}`"),
                )
            })?;
        if let Some(decided_at) = record.decided_at.take() {
            record.earlier.push(EarlierDecision {
                state: record.state,
                decided_at,
                note: record.note.take(),
            });
        }
        record.state = match decision {
            ReviewDecision::Confirm => ReviewState::Confirmed,
            ReviewDecision::Reject => ReviewState::Rejected,
        };
        record.decided_at = Some(now_timestamp());
        record.note = note;
        self.write(&record)?;
        Ok(record)
    }

    /// The requests matching `filter` and `env`, newest first.
    pub fn list(&self, filter: ReviewFilter, env: Option<&str>) -> Vec<ReviewInfo> {
        let mut all = self.all();
        all.retain(|record| {
            let waiting = record.state == ReviewState::Waiting;
            let wanted = match filter {
                ReviewFilter::Waiting => waiting,
                ReviewFilter::Decided => !waiting,
                ReviewFilter::All => true,
            };
            wanted && env.is_none_or(|env| record.env == env)
        });
        all.reverse();
        all.iter().map(ReviewRecord::info).collect()
    }

    /// The node's mark: its latest request (Q5 item 3).
    pub fn mark_of(all: &[ReviewRecord], env: &str, node: &str) -> Option<NodeReview> {
        all.iter()
            .rev()
            .find(|record| record.env == env && record.node == node)
            .map(ReviewRecord::mark)
    }

    /// Every node with a decided request, and the request: they are kept
    /// like nodes evidence refers to (Q5 item 4).
    pub fn decided_nodes(&self) -> Vec<(String, NodeRef)> {
        self.all()
            .into_iter()
            .filter(|record| record.state != ReviewState::Waiting)
            .map(|record| {
                (
                    record.review,
                    NodeRef {
                        workspace: record.env,
                        checkpoint: record.node,
                    },
                )
            })
            .collect()
    }

    fn write(&self, record: &ReviewRecord) -> Result<(), ApiError> {
        fs::create_dir_all(&self.dir).map_err(|error| {
            ApiError::internal(format!("cannot create {}: {error}", self.dir.display()))
        })?;
        let path = self.dir.join(format!("{}.json", record.review));
        write_json_atomic(&path, record).map_err(|error| {
            ApiError::internal(format!("cannot write {}: {error}", path.display()))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn home(tag: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "sysemble-review-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn a_node_is_asked_once_until_decided_and_the_last_decision_stands() {
        let home = home("once");
        let store = ReviewStore::new(&home);
        let first = store
            .request("dev", "c1", "s", Some("look".into()))
            .unwrap();
        assert_eq!(first.review, "r1");
        assert_eq!(store.request("dev", "c1", "s", None).unwrap().review, "r1");
        let other = store.request("dev", "c2", "s", None).unwrap();
        assert_eq!(other.review, "r2");
        store
            .decide("r1", ReviewDecision::Reject, Some("no".into()))
            .unwrap();
        let decided = store.decide("r1", ReviewDecision::Confirm, None).unwrap();
        assert_eq!(decided.state, ReviewState::Confirmed);
        assert_eq!(decided.note, None);
        assert_eq!(decided.earlier.len(), 1);
        assert_eq!(decided.earlier[0].state, ReviewState::Rejected);
        assert_eq!(decided.earlier[0].note.as_deref(), Some("no"));
        // Decided: asking again makes a new one, which is now the mark.
        assert_eq!(store.request("dev", "c1", "s", None).unwrap().review, "r3");
        let all = store.all();
        assert_eq!(
            ReviewStore::mark_of(&all, "dev", "c1").unwrap().state,
            ReviewState::Waiting
        );
        assert_eq!(store.decided_nodes().len(), 1);
        assert_eq!(
            store
                .list(ReviewFilter::Waiting, None)
                .iter()
                .map(|info| info.review.as_str())
                .collect::<Vec<_>>(),
            ["r3", "r2"]
        );
        assert_eq!(
            store
                .decide("r9", ReviewDecision::Confirm, None)
                .unwrap_err()
                .code,
            ErrorCode::SysembleNotFound
        );
        let _ = fs::remove_dir_all(&home);
    }
}
