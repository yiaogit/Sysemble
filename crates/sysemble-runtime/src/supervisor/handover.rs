//! What is kept about the times the user took a workspace over (design
//! 0021 §2.3): one file per workspace, in the workspace's directory on the
//! host, which nothing inside the workspace can reach.
//!
//! The file is a convenience, not a source of truth: the two rows in the
//! operation log say that a takeover and a handback happened, and the
//! checkpoints are there whatever this file says. A file that is missing or
//! does not read is "no handover yet".

use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sysemble_api::HandoverInfo;

use super::record::{read_typed, write_json_atomic};

/// How many handovers the file keeps; older ones are dropped from it.
pub const HANDOVERS_KEPT: usize = 20;

/// One handover as it is stored.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HandoverRecord {
    pub taken_at: String,
    #[serde(default)]
    pub returned_at: Option<String>,
    #[serde(default)]
    pub before: Option<String>,
    #[serde(default)]
    pub after: Option<String>,
    #[serde(default)]
    pub discarded: bool,
}

impl HandoverRecord {
    /// The record as `env.status` gives it. `next` is the command that
    /// shows what the user changed: there is one only when the changes are
    /// still on the workspace and there is a state to compare them with.
    pub fn info(&self, env: &str) -> HandoverInfo {
        // Both ends when both were kept: exactly what the user did. Without
        // the later one, the workspace as it is now stands in for it.
        let next = match (&self.returned_at, &self.before, self.discarded) {
            (Some(_), Some(before), false) => Some(match &self.after {
                Some(after) => format!("sysemble env diff {env} --from {before} --to {after}"),
                None => format!("sysemble env diff {env} --from {before}"),
            }),
            _ => None,
        };
        HandoverInfo {
            taken_at: self.taken_at.clone(),
            returned_at: self.returned_at.clone(),
            before: self.before.clone(),
            after: self.after.clone(),
            discarded: self.discarded,
            next,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct HandoverFile {
    #[serde(default)]
    handovers: Vec<HandoverRecord>,
}

/// The handovers of one workspace, oldest first.
#[derive(Debug, Clone)]
pub struct Handovers {
    path: PathBuf,
}

impl Handovers {
    pub fn new(workspace_dir: &Path) -> Self {
        Self {
            path: workspace_dir.join("handovers.json"),
        }
    }

    fn read(&self) -> Vec<HandoverRecord> {
        read_typed::<HandoverFile>(&self.path)
            .ok()
            .flatten()
            .map(|file| file.handovers)
            .unwrap_or_default()
    }

    fn write(&self, mut handovers: Vec<HandoverRecord>) -> io::Result<()> {
        if handovers.len() > HANDOVERS_KEPT {
            let extra = handovers.len() - HANDOVERS_KEPT;
            handovers.drain(..extra);
        }
        write_json_atomic(&self.path, &HandoverFile { handovers })
    }

    /// The last handover, open or closed.
    pub fn last(&self) -> Option<HandoverRecord> {
        self.read().pop()
    }

    /// The handover the user has not closed yet, if the last one is open.
    pub fn open(&self) -> Option<HandoverRecord> {
        self.last().filter(|record| record.returned_at.is_none())
    }

    /// A takeover began. An open handover that was never closed (the file
    /// was written and the runtime stopped before the handback) is closed
    /// as it stands, so that the new one is the last.
    pub fn begin(&self, taken_at: &str, before: Option<String>) -> io::Result<()> {
        let mut handovers = self.read();
        if let Some(last) = handovers.last_mut() {
            if last.returned_at.is_none() {
                last.returned_at = Some(taken_at.to_string());
            }
        }
        handovers.push(HandoverRecord {
            taken_at: taken_at.to_string(),
            returned_at: None,
            before,
            after: None,
            discarded: false,
        });
        self.write(handovers)
    }

    /// The open handover ended. With no open one (the file was lost while
    /// the user was in control) a record is made of what is known.
    pub fn end(
        &self,
        returned_at: &str,
        after: Option<String>,
        discarded: bool,
    ) -> io::Result<HandoverRecord> {
        let mut handovers = self.read();
        let open = matches!(handovers.last(), Some(last) if last.returned_at.is_none());
        if !open {
            handovers.push(HandoverRecord {
                taken_at: returned_at.to_string(),
                returned_at: None,
                before: None,
                after: None,
                discarded: false,
            });
        }
        let last = handovers.last_mut().expect("one was just ensured");
        last.returned_at = Some(returned_at.to_string());
        last.after = after;
        last.discarded = discarded;
        let closed = last.clone();
        self.write(handovers)?;
        Ok(closed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Scratch(PathBuf);

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn handovers() -> (Scratch, Handovers) {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "sysemble-handover-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let handovers = Handovers::new(&dir);
        (Scratch(dir), handovers)
    }

    #[test]
    fn a_handover_is_opened_and_closed_and_says_how_to_see_the_changes() {
        let (_dir, handovers) = handovers();
        assert_eq!(handovers.last(), None);
        handovers.begin("t1", Some("c3".to_string())).unwrap();
        let open = handovers.open().unwrap();
        assert_eq!(open.before.as_deref(), Some("c3"));
        // Not handed back yet: nothing to compare.
        assert_eq!(open.info("dev").next, None);

        let closed = handovers.end("t2", Some("c4".to_string()), false).unwrap();
        assert_eq!(handovers.open(), None);
        assert_eq!(handovers.last().unwrap(), closed);
        let info = closed.info("dev");
        assert_eq!(info.taken_at, "t1");
        assert_eq!(info.returned_at.as_deref(), Some("t2"));
        assert_eq!(info.before.as_deref(), Some("c3"));
        assert_eq!(info.after.as_deref(), Some("c4"));
        assert!(!info.discarded);
        assert_eq!(
            info.next.as_deref(),
            Some("sysemble env diff dev --from c3 --to c4")
        );
    }

    #[test]
    fn a_discarded_handover_and_one_without_a_state_before_have_nothing_to_compare() {
        let (_dir, handovers) = handovers();
        handovers.begin("t1", Some("c1".to_string())).unwrap();
        let discarded = handovers.end("t2", Some("c2".to_string()), true).unwrap();
        assert!(discarded.discarded);
        assert_eq!(discarded.info("dev").next, None);

        handovers.begin("t3", None).unwrap();
        let no_before = handovers.end("t4", Some("c3".to_string()), false).unwrap();
        assert_eq!(no_before.info("dev").next, None);

        // The state before was kept, the one at the handback was not: the
        // workspace as it is now is compared.
        handovers.begin("t5", Some("c4".to_string())).unwrap();
        let no_after = handovers.end("t6", None, false).unwrap();
        assert_eq!(
            no_after.info("dev").next.as_deref(),
            Some("sysemble env diff dev --from c4")
        );
    }

    #[test]
    fn a_file_that_does_not_read_is_no_handover_and_can_be_written_over() {
        let (dir, handovers) = handovers();
        std::fs::write(dir.0.join("handovers.json"), b"{not json").unwrap();
        assert_eq!(handovers.last(), None);
        // A handback with nothing open still leaves a record of itself.
        let closed = handovers.end("t9", None, false).unwrap();
        assert_eq!(closed.taken_at, "t9");
        assert_eq!(closed.returned_at.as_deref(), Some("t9"));
        assert_eq!(handovers.last().unwrap(), closed);
    }

    #[test]
    fn a_takeover_over_an_open_handover_closes_the_old_one() {
        let (_dir, handovers) = handovers();
        handovers.begin("t1", Some("c1".to_string())).unwrap();
        handovers.begin("t2", Some("c2".to_string())).unwrap();
        let all = handovers.read();
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].returned_at.as_deref(), Some("t2"));
        assert_eq!(all[1].returned_at, None);
        assert_eq!(all[1].before.as_deref(), Some("c2"));
    }

    #[test]
    fn only_the_newest_handovers_are_kept() {
        let (_dir, handovers) = handovers();
        for index in 0..(HANDOVERS_KEPT + 3) {
            handovers.begin(&format!("in{index}"), None).unwrap();
            handovers.end(&format!("out{index}"), None, false).unwrap();
        }
        let all = handovers.read();
        assert_eq!(all.len(), HANDOVERS_KEPT);
        assert_eq!(all[0].taken_at, "in3");
        assert_eq!(
            all.last().unwrap().taken_at,
            format!("in{}", HANDOVERS_KEPT + 2)
        );
    }
}
