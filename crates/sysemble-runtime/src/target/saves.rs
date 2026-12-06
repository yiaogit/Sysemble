//! `target.checkpoint`, `target.restore` and `target.diff` (contract L5;
//! design 0012 §3).
//!
//! A save point is a copy of the stopped target's disks, kept by the tool
//! next to them inside the workspace. The host keeps nothing about save
//! points: which ones exist is asked every time.
//!
//! The driver call can take as long as copying a disk does. It runs without
//! the one-target-call-at-a-time lock, so the target's status and serial log
//! are served meanwhile; that the target is not started underneath is the
//! tool's own lock's business. The lock is held to find out which target is
//! meant, and again briefly to word a failure that needs another look.

use serde_json::Value;
use sysemble_api::{ApiError, ErrorCode, TargetCheckpointResult, TargetRestoreResult};

use super::driver::{DriverError, DriverErrorKind, StatusReport};
use super::launch::Instance;
use super::service::{common, Target};
use super::store::MadeBy;
use super::wire::{clean_chars, MESSAGE_MAX_CHARS};

/// Which of the three is being done; decides how a failure is worded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Keeping<'a> {
    Checkpoint,
    Restore { id: &'a str },
    Diff { from: &'a str, to: Option<&'a str> },
}

impl Keeping<'_> {
    /// The save points this call names.
    fn asked(&self) -> Vec<&str> {
        match *self {
            Keeping::Checkpoint => Vec::new(),
            Keeping::Restore { id } => vec![id],
            Keeping::Diff { from, to } => std::iter::once(from).chain(to).collect(),
        }
    }
}

fn list(saves: &[String]) -> String {
    if saves.is_empty() {
        "it has none".to_string()
    } else {
        format!("it has: {}", saves.join(", "))
    }
}

impl Target<'_> {
    /// The target this workspace has, as the host knows it. Call with the
    /// target-call lock held.
    ///
    /// Taking a save point of a target, or putting one back, is putting work
    /// into it: a target a self-test left behind is the agent's from here
    /// on, and the next self-test will not replace it (design 0013 §1.3).
    /// That is recorded now, while the lock is held — not after the copy,
    /// which runs without it; an attempt that then fails has cost one
    /// refusal at most.
    pub fn saves_prepare(&self) -> Result<Instance, ApiError> {
        match self.record()? {
            Some(mut record) => {
                if record.made_by != MadeBy::Agent {
                    record.made_by = MadeBy::Agent;
                    self.save(&record)?;
                }
                Ok(record.instance)
            }
            None => Err(self.no_target()),
        }
    }

    fn stop_first(&self) -> ApiError {
        ApiError::new(
            ErrorCode::SysembleBusy,
            format!(
                "the target of `{}` is running; save points are taken, restored and compared only while it is stopped",
                self.name
            ),
        )
        .with_next(format!(
            "stop it and keep its disks: sysemble target down {workspace}{named} --keep (that is a power cut: what the target has not written to its disk yet is lost, so first run: sysemble target exec {workspace}{named} -- sync)",
            workspace = self.name,
            named = self.store.name_option()
        ))
    }

    fn no_save_point(&self, missing: &str, saves: &[String]) -> ApiError {
        ApiError::new(
            ErrorCode::SysembleNotFound,
            format!(
                "the target of `{}` has no save point `{missing}`; {}",
                self.name,
                list(saves)
            ),
        )
        .with_next(format!(
            "take one while it is stopped: sysemble target checkpoint {}",
            self.name
        ))
    }

    /// `target.checkpoint`: the driver call. No lock is needed.
    pub fn checkpoint(&self, instance: &Instance) -> Result<TargetCheckpointResult, DriverError> {
        let saved = self.driver.save(instance)?;
        Ok(TargetCheckpointResult {
            checkpoint: saved.id,
        })
    }

    /// `target.restore`: the driver call. No lock is needed.
    pub fn restore(
        &self,
        instance: &Instance,
        id: &str,
    ) -> Result<TargetRestoreResult, DriverError> {
        let loaded = self.driver.load(instance, id)?;
        Ok(TargetRestoreResult {
            checkpoint: loaded.id,
        })
    }

    /// What `target.diff` answers itself, before there is a job: no target,
    /// a running target, a save point that does not exist. Call with the
    /// target-call lock held.
    pub fn diff_check(&self, from: &str, to: Option<&str>) -> Result<Instance, ApiError> {
        let Some((record, status)) = self.present()? else {
            return Err(self.no_target());
        };
        if status.running {
            return Err(self.stop_first());
        }
        for id in std::iter::once(from).chain(to) {
            if !status.saves.iter().any(|save| save == id) {
                return Err(self.no_save_point(id, &status.saves));
            }
        }
        Ok(record.instance)
    }

    /// `target.diff`: the driver call, made by the job. No lock is needed.
    pub fn diff(
        &self,
        instance: &Instance,
        from: &str,
        to: Option<&str>,
    ) -> Result<Value, DriverError> {
        self.driver.diff(instance, from, to)
    }

    /// What a failed driver call of this family is answered with (design
    /// 0012 §3.2). `locked` says whether the caller holds the target-call
    /// lock: only then is the target looked at again, and its record removed
    /// when it turns out to be gone.
    pub fn saves_error(
        &self,
        error: DriverError,
        instance: &Instance,
        keeping: Keeping<'_>,
        locked: bool,
    ) -> ApiError {
        let said = clean_chars(&error.message, MESSAGE_MAX_CHARS);
        match error.kind {
            DriverErrorKind::Running => self.stop_first(),
            DriverErrorKind::NotFound => {
                // The tool says this both for "no such target" and for "no
                // such save point". Which one it is, the target's status
                // tells — when it can be asked.
                let status = if locked {
                    self.driver.status(instance).ok()
                } else {
                    None
                };
                match status {
                    Some(StatusReport::Absent) => {
                        self.forget();
                        self.no_target()
                    }
                    // Started since the tool looked: whatever else is true,
                    // it has to be stopped before this can be done.
                    Some(StatusReport::Present(status)) if status.running => self.stop_first(),
                    Some(StatusReport::Present(status)) => {
                        let missing = keeping
                            .asked()
                            .into_iter()
                            .find(|id| !status.saves.iter().any(|save| save == id));
                        match missing {
                            Some(id) => self.no_save_point(id, &status.saves),
                            None => ApiError::new(
                                ErrorCode::SysembleNotFound,
                                format!(
                                    "the target of `{}` did not find what this needs: {said}",
                                    self.name
                                ),
                            ),
                        }
                    }
                    None => ApiError::new(
                        ErrorCode::SysembleNotFound,
                        format!(
                            "the target of `{}` or the save point is not there: {said}",
                            self.name
                        ),
                    )
                    .with_next(format!("look at it: sysemble target status {}", self.name)),
                }
            }
            DriverErrorKind::NoSpace => ApiError::new(
                ErrorCode::SysembleBudgetExceeded,
                format!(
                    "workspace `{}` has no room for this: {said}",
                    self.name
                ),
            )
            .with_next(format!(
                "free space inside the workspace, or remove the target with its save points: sysemble target down {}{}",
                self.name,
                self.store.name_option()
            )),
            DriverErrorKind::Mismatch => {
                let untouched = match keeping {
                    Keeping::Restore { .. } => "the target's current disks were not touched",
                    _ => "nothing was changed",
                };
                ApiError::new(
                    ErrorCode::SysembleIntegrity,
                    format!(
                        "a save point of the target of `{}` is not what was recorded when it was taken: {said}; {untouched}",
                        self.name
                    ),
                )
            }
            DriverErrorKind::Invalid if keeping == Keeping::Checkpoint => {
                ApiError::invalid(format!(
                    "the target of `{}` cannot have a save point: {said}",
                    self.name
                ))
            }
            _ => common(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::target::fake::FakeTarget;
    use crate::target::launch::in_workspace;
    use crate::target::store::TargetStore;
    use std::path::PathBuf;

    struct Bench {
        dir: PathBuf,
        driver: FakeTarget,
    }

    impl Bench {
        fn new(tag: &str) -> Bench {
            let dir = std::env::temp_dir().join(format!(
                "sysemble-saves-{tag}-{}-{}",
                std::process::id(),
                crate::oplog::now_timestamp().replace([':', '.'], "")
            ));
            std::fs::create_dir_all(&dir).unwrap();
            Bench {
                dir,
                driver: FakeTarget::new(),
            }
        }

        fn target(&self) -> Target<'_> {
            Target {
                name: "dev",
                store: TargetStore::new(&self.dir, "dev"),
                driver: &self.driver,
            }
        }

        /// A stopped target; returns which one.
        fn stopped(&self) -> Instance {
            let definition =
                b"apiVersion: sysemble.dev/target/v1\nimage: out/disk.img\narch: x86_64\n";
            let target = self.target();
            target.up_new(definition, 8192, &in_workspace).unwrap();
            target.down(true).unwrap();
            target.saves_prepare().unwrap()
        }
    }

    impl Drop for Bench {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    fn says(kind: DriverErrorKind, message: &str) -> DriverError {
        DriverError::new(kind, message)
    }

    #[test]
    fn without_a_target_there_is_nothing_to_keep() {
        let bench = Bench::new("none");
        let target = bench.target();
        assert_eq!(
            target.saves_prepare().unwrap_err().code,
            ErrorCode::SysembleNotFound
        );
        assert_eq!(
            target.diff_check("t1", None).unwrap_err().code,
            ErrorCode::SysembleNotFound
        );
        assert!(bench.driver.calls().is_empty(), "the driver was asked");
    }

    #[test]
    fn save_points_are_numbered_listed_and_bring_the_disk_back() {
        let bench = Bench::new("round");
        let instance = bench.stopped();
        let target = bench.target();

        bench.driver.set_file("/etc/first", b"1");
        assert_eq!(target.checkpoint(&instance).unwrap().checkpoint, "t1");
        bench.driver.set_file("/etc/second", b"2");
        assert_eq!(target.checkpoint(&instance).unwrap().checkpoint, "t2");
        assert_eq!(target.status().unwrap().checkpoints, ["t1", "t2"]);

        bench.driver.set_file("/etc/third", b"3");
        assert_eq!(target.restore(&instance, "t1").unwrap().checkpoint, "t1");
        let disk = bench.driver.disk_files();
        assert_eq!(disk.keys().collect::<Vec<_>>(), ["/etc/first"]);
        // Going back does not take the later save point away.
        assert_eq!(target.status().unwrap().checkpoints, ["t1", "t2"]);
        assert_eq!(target.restore(&instance, "t2").unwrap().checkpoint, "t2");
        assert_eq!(bench.driver.disk_files().len(), 2);
    }

    #[test]
    fn a_running_target_is_busy_and_the_way_out_is_named() {
        let bench = Bench::new("running");
        let instance = bench.stopped();
        let target = bench.target();
        target.checkpoint(&instance).unwrap();
        target.up_again().unwrap();

        for (result, keeping) in [
            (
                target.checkpoint(&instance).map(|_| ()),
                Keeping::Checkpoint,
            ),
            (
                target.restore(&instance, "t1").map(|_| ()),
                Keeping::Restore { id: "t1" },
            ),
            (
                target.diff(&instance, "t1", None).map(|_| ()),
                Keeping::Diff {
                    from: "t1",
                    to: None,
                },
            ),
        ] {
            let error = target.saves_error(result.unwrap_err(), &instance, keeping, true);
            assert_eq!(error.code, ErrorCode::SysembleBusy, "{keeping:?}");
            assert!(
                error
                    .next
                    .as_deref()
                    .is_some_and(|next| next.contains("target down dev --keep")),
                "{error:?}"
            );
        }
        // The method's own answer, before a job exists.
        let error = target.diff_check("t1", None).unwrap_err();
        assert_eq!(error.code, ErrorCode::SysembleBusy);
        assert!(error.next.unwrap().contains("--keep"));
    }

    #[test]
    fn a_save_point_that_is_not_there_is_named_with_the_ones_that_are() {
        let bench = Bench::new("missing");
        let instance = bench.stopped();
        let target = bench.target();
        target.checkpoint(&instance).unwrap();

        let error = target.diff_check("t1", Some("t7")).unwrap_err();
        assert_eq!(error.code, ErrorCode::SysembleNotFound);
        assert!(error.message.contains("`t7`"), "{}", error.message);
        assert!(error.message.contains("it has: t1"), "{}", error.message);
        assert!(target.diff_check("t1", None).is_ok());

        let failure = target.restore(&instance, "t9").unwrap_err();
        assert_eq!(failure.kind, DriverErrorKind::NotFound);
        let error = target.saves_error(failure, &instance, Keeping::Restore { id: "t9" }, true);
        assert_eq!(error.code, ErrorCode::SysembleNotFound);
        assert!(error.message.contains("`t9`"), "{}", error.message);
        assert!(error.message.contains("it has: t1"), "{}", error.message);
        // The target is still known.
        assert!(target.record().unwrap().is_some());
    }

    #[test]
    fn not_found_from_a_target_that_runs_by_now_is_answered_with_stop_it_first() {
        let bench = Bench::new("raced");
        let instance = bench.stopped();
        let target = bench.target();
        target.checkpoint(&instance).unwrap();
        // The tool looked while it was stopped and found no t9; by the time
        // the host looks again, the target has been started.
        let failure = target.restore(&instance, "t9").unwrap_err();
        assert_eq!(failure.kind, DriverErrorKind::NotFound);
        target.up_again().unwrap();
        let error = target.saves_error(failure, &instance, Keeping::Restore { id: "t9" }, true);
        assert_eq!(error.code, ErrorCode::SysembleBusy);
        assert!(error.next.unwrap().contains("--keep"));
    }

    #[test]
    fn a_target_that_is_gone_is_forgotten_only_when_it_can_be_looked_at() {
        let bench = Bench::new("gone");
        let instance = bench.stopped();
        let target = bench.target();
        bench.driver.vanish();

        let failure = target.checkpoint(&instance).unwrap_err();
        assert_eq!(failure.kind, DriverErrorKind::NotFound);
        // Without the lock: answered, but nothing is concluded or removed.
        let error = target.saves_error(failure.clone(), &instance, Keeping::Checkpoint, false);
        assert_eq!(error.code, ErrorCode::SysembleNotFound);
        assert!(target.record().unwrap().is_some());
        // With it: the record goes, and the answer is "no target".
        let error = target.saves_error(failure, &instance, Keeping::Checkpoint, true);
        assert_eq!(error.code, ErrorCode::SysembleNotFound);
        assert!(error.message.contains("has no target"), "{}", error.message);
        assert!(target.record().unwrap().is_none());
    }

    #[test]
    fn the_other_refusals_of_the_tool_have_their_own_codes() {
        let bench = Bench::new("codes");
        let instance = bench.stopped();
        let target = bench.target();
        let restore = Keeping::Restore { id: "t1" };

        let error = target.saves_error(
            says(DriverErrorKind::NoSpace, "needs 900 MiB, 120 MiB are free"),
            &instance,
            Keeping::Checkpoint,
            true,
        );
        assert_eq!(error.code, ErrorCode::SysembleBudgetExceeded);
        assert!(error.message.contains("needs 900 MiB"), "{}", error.message);
        assert!(error.next.unwrap().contains("target down dev"));

        let error = target.saves_error(
            says(DriverErrorKind::Mismatch, "overlay.qcow2 differs"),
            &instance,
            restore,
            true,
        );
        assert_eq!(error.code, ErrorCode::SysembleIntegrity);
        assert!(error.message.contains("overlay.qcow2 differs"));
        assert!(error.message.contains("current disks were not touched"));

        let error = target.saves_error(
            says(DriverErrorKind::Invalid, "no disk that changes"),
            &instance,
            Keeping::Checkpoint,
            true,
        );
        assert_eq!(error.code, ErrorCode::SysembleInvalidArgument);
        // The same word from `load` is not something the host should send.
        let error = target.saves_error(
            says(DriverErrorKind::Invalid, "odd"),
            &instance,
            restore,
            true,
        );
        assert_eq!(error.code, ErrorCode::SysembleInternal);

        for (kind, code) in [
            (DriverErrorKind::Busy, ErrorCode::SysembleBusy),
            (DriverErrorKind::Timeout, ErrorCode::SysembleTimeout),
            (
                DriverErrorKind::Unreachable,
                ErrorCode::SysembleGuestUnreachable,
            ),
            (DriverErrorKind::Malformed, ErrorCode::SysembleInternal),
            (DriverErrorKind::Unsupported, ErrorCode::SysembleInternal),
            (DriverErrorKind::Internal, ErrorCode::SysembleInternal),
        ] {
            let error = target.saves_error(says(kind, "why"), &instance, restore, true);
            assert_eq!(error.code, code, "{kind:?}");
        }
    }

    #[test]
    fn a_target_with_nothing_that_changes_cannot_have_a_save_point() {
        let bench = Bench::new("nothing");
        let definition = b"apiVersion: sysemble.dev/target/v1\nimage: out/live.iso\narch: x86_64\nfirmware: bios\n";
        let target = bench.target();
        target.up_new(definition, 8192, &in_workspace).unwrap();
        target.down(true).unwrap();
        let instance = target.saves_prepare().unwrap();
        let failure = target.checkpoint(&instance).unwrap_err();
        let error = target.saves_error(failure, &instance, Keeping::Checkpoint, true);
        assert_eq!(error.code, ErrorCode::SysembleInvalidArgument);
    }

    #[test]
    fn a_comparison_lists_what_was_added_removed_and_changed() {
        let bench = Bench::new("diff");
        let instance = bench.stopped();
        let target = bench.target();
        bench.driver.set_file("/etc/kept", b"same");
        bench.driver.set_file("/etc/changed", b"before");
        bench.driver.set_file("/etc/removed", b"x");
        target.checkpoint(&instance).unwrap();
        bench.driver.set_file("/etc/changed", b"after");
        bench.driver.set_file("/etc/added", b"new");
        target.checkpoint(&instance).unwrap();
        target.restore(&instance, "t1").unwrap();

        // t1 against now: now is t1 again.
        let report = target.diff(&instance, "t1", None).unwrap();
        let files = &report["disks"][0]["partitions"][0]["report"]["files"];
        assert_eq!(files["added"].as_array().unwrap().len(), 0);
        assert_eq!(files["modified"].as_array().unwrap().len(), 0);

        let report = target.diff(&instance, "t1", Some("t2")).unwrap();
        assert_eq!(report["from"], "t1");
        assert_eq!(report["to"], "t2");
        let files = &report["disks"][0]["partitions"][0]["report"]["files"];
        assert_eq!(files["added"][0]["path"], "/etc/added");
        assert_eq!(files["modified"][0]["path"], "/etc/changed");
        assert_eq!(files["removed"].as_array().unwrap().len(), 0);
    }
}
