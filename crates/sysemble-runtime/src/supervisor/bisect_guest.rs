//! The workspace side of a bisection, in the workspace (design 0015 §3):
//! the commands of §3.1–§3.3 through the executor, as the login user, the
//! control check before each, and the build as a managed unit.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use sysemble_api::{ApiError, ErrorCode, BISECT_DIR};

use super::Supervisor;
use crate::bisect::workbench::{
    commit_id, source_below, subject_of, tail_of, BisectOf, Built, WorkError, Workbench,
};
use crate::exec::{CapturedOutput, ExecRequest, UnitLogPaths, UnitSpec, WorkspaceAccess};

const GIT_TIMEOUT: Duration = Duration::from_secs(30);
const WAIT_STEP: Duration = Duration::from_secs(1);

pub(super) struct GuestWorkbench {
    supervisor: Arc<Supervisor>,
    of: BisectOf,
    /// `/work` in the product; a temporary directory in tests whose shared
    /// root is that same directory.
    work_root: PathBuf,
    /// Test-only: the access to run against, when there is no ready record.
    access: Option<WorkspaceAccess>,
    sequence: AtomicU64,
}

impl GuestWorkbench {
    pub(super) fn new(supervisor: Arc<Supervisor>, of: BisectOf) -> Self {
        Self {
            supervisor,
            of,
            work_root: PathBuf::from("/work"),
            access: None,
            sequence: AtomicU64::new(0),
        }
    }

    /// Test-only: run the same commands against a temporary directory that
    /// is also the workspace's shared root.
    #[cfg(test)]
    pub(super) fn for_test(
        supervisor: Arc<Supervisor>,
        of: BisectOf,
        access: WorkspaceAccess,
        root: impl Into<PathBuf>,
    ) -> Self {
        Self {
            supervisor,
            of,
            work_root: root.into(),
            access: Some(access),
            sequence: AtomicU64::new(0),
        }
    }

    fn check(&self) -> Result<WorkspaceAccess, WorkError> {
        self.supervisor
            .admit_shared(&self.of.workspace, "bisect.run", self.of.actor)
            .map_err(api_to_work)?;
        if let Some(access) = &self.access {
            return Ok(access.clone());
        }
        let (_record, access) = self
            .supervisor
            .ready_access(&self.of.workspace)
            .map_err(api_to_work)?;
        Ok(access)
    }

    fn source(&self) -> PathBuf {
        self.work_root.join(source_below(&self.of.job))
    }

    fn git(&self, access: &WorkspaceAccess, extra: &[&str]) -> Result<CapturedOutput, WorkError> {
        let mut argv = vec![
            "git".to_string(),
            "-c".to_string(),
            "safe.directory=*".to_string(),
            "-C".to_string(),
            self.source().to_string_lossy().to_string(),
        ];
        argv.extend(extra.iter().map(|value| value.to_string()));
        self.capture(access, argv)
    }

    fn git_combined(
        &self,
        access: &WorkspaceAccess,
        extra: &[&str],
    ) -> Result<CapturedOutput, WorkError> {
        let mut argv = vec![
            "sh".to_string(),
            "-c".to_string(),
            "exec 2>&1; \"$@\"".to_string(),
            "sh".to_string(),
            "git".to_string(),
            "-c".to_string(),
            "safe.directory=*".to_string(),
            "-C".to_string(),
            self.source().to_string_lossy().to_string(),
        ];
        argv.extend(extra.iter().map(|value| value.to_string()));
        self.capture(access, argv)
    }

    fn capture(
        &self,
        access: &WorkspaceAccess,
        argv: Vec<String>,
    ) -> Result<CapturedOutput, WorkError> {
        self.supervisor
            .config
            .executor
            .capture(
                access,
                &ExecRequest {
                    argv,
                    env: BTreeMap::new(),
                    timeout: Some(GIT_TIMEOUT),
                },
            )
            .map_err(exec_to_work)
    }

    fn output(captured: &CapturedOutput) -> String {
        String::from_utf8_lossy(&captured.stdout)
            .trim_end()
            .to_string()
    }
}

fn api_to_work(error: ApiError) -> WorkError {
    if error.code == ErrorCode::SysembleUserInControl {
        WorkError::UserInControl
    } else if error.code == ErrorCode::SysembleGuestUnreachable {
        WorkError::Unreachable(error.message)
    } else {
        WorkError::Failed(error.message)
    }
}

fn exec_to_work(error: crate::exec::ExecError) -> WorkError {
    match error {
        crate::exec::ExecError::GuestUnreachable(message) => WorkError::Unreachable(message),
        other => WorkError::Failed(other.to_string()),
    }
}

fn valid_commit(text: &str) -> Result<String, WorkError> {
    commit_id(text)
}

impl Workbench for GuestWorkbench {
    fn prepare(&self) -> Result<(), WorkError> {
        let access = self.check()?;
        let source = self.source();
        let parent = source.parent().unwrap_or_else(|| Path::new("/work"));
        let mkdir = self.capture(
            &access,
            vec![
                "mkdir".to_string(),
                "-p".to_string(),
                parent.to_string_lossy().to_string(),
            ],
        )?;
        if mkdir.exit_code != 0 {
            return Err(WorkError::Failed(Self::output(&mkdir)));
        }
        let ignore = self.work_root.join(".sysemble/.gitignore");
        let written = self.capture(
            &access,
            vec![
                "sh".to_string(),
                "-c".to_string(),
                "printf '*\\n' > \"$1\"".to_string(),
                "sh".to_string(),
                ignore.to_string_lossy().to_string(),
            ],
        )?;
        if written.exit_code != 0 {
            return Err(WorkError::Failed(Self::output(&written)));
        }
        let removed = self.capture(
            &access,
            vec![
                "rm".to_string(),
                "-rf".to_string(),
                source.to_string_lossy().to_string(),
            ],
        )?;
        if removed.exit_code != 0 {
            return Err(WorkError::Failed(Self::output(&removed)));
        }
        let cloned = self.capture(
            &access,
            vec![
                "git".to_string(),
                "-c".to_string(),
                "safe.directory=*".to_string(),
                "clone".to_string(),
                "--quiet".to_string(),
                "--shared".to_string(),
                "--no-checkout".to_string(),
                self.work_root.to_string_lossy().to_string(),
                source.to_string_lossy().to_string(),
            ],
        )?;
        if cloned.exit_code != 0 {
            return Err(WorkError::Failed(Self::output(&cloned)));
        }
        Ok(())
    }

    fn resolve(&self, rev: &str) -> Result<Option<String>, WorkError> {
        let access = self.check()?;
        let captured = self.git(
            &access,
            &[
                "rev-parse",
                "--verify",
                "--quiet",
                "--end-of-options",
                &format!("{rev}^{{commit}}"),
            ],
        )?;
        if captured.exit_code != 0 {
            return Ok(None);
        }
        Ok(Some(valid_commit(&Self::output(&captured))?))
    }

    fn is_ancestor(&self, ancestor: &str, descendant: &str) -> Result<bool, WorkError> {
        let access = self.check()?;
        let captured = self.git(
            &access,
            &["merge-base", "--is-ancestor", ancestor, descendant],
        )?;
        match captured.exit_code {
            0 => Ok(true),
            1 => Ok(false),
            _ => Err(WorkError::Failed(Self::output(&captured))),
        }
    }

    fn first_parent_line(
        &self,
        good: &str,
        bad: &str,
        max: usize,
    ) -> Result<Vec<String>, WorkError> {
        let access = self.check()?;
        let range = format!("{good}..{bad}");
        let count = format!("--max-count={max}");
        let captured = self.git(&access, &["rev-list", "--first-parent", &count, &range])?;
        if captured.exit_code != 0 {
            return Err(WorkError::Failed(Self::output(&captured)));
        }
        let mut line = Vec::new();
        for text in Self::output(&captured).lines() {
            line.push(valid_commit(text)?);
        }
        Ok(line)
    }

    fn first_parent(&self, commit: &str) -> Result<Option<String>, WorkError> {
        let access = self.check()?;
        let target = format!("{commit}^1");
        let captured = self.git(&access, &["rev-parse", "--verify", "--quiet", &target])?;
        if captured.exit_code != 0 {
            return Ok(None);
        }
        Ok(Some(valid_commit(&Self::output(&captured))?))
    }

    fn subject(&self, commit: &str) -> Result<String, WorkError> {
        let access = self.check()?;
        let captured = self.git(&access, &["log", "-1", "--format=%s", commit])?;
        if captured.exit_code != 0 {
            return Err(WorkError::Failed(Self::output(&captured)));
        }
        Ok(subject_of(&captured.stdout))
    }

    fn check_out(&self, commit: &str) -> Result<Result<(), String>, WorkError> {
        let commit = valid_commit(commit)?;
        let access = self.check()?;
        let checked = self.git_combined(
            &access,
            &[
                "checkout",
                "--quiet",
                "--force",
                "--detach",
                commit.as_str(),
            ],
        )?;
        if checked.exit_code != 0 {
            return Ok(Err(Self::output(&checked)));
        }
        let cleaned = self.git_combined(&access, &["clean", "-ffdxq"])?;
        if cleaned.exit_code != 0 {
            return Ok(Err(Self::output(&cleaned)));
        }
        Ok(Ok(()))
    }

    fn build(
        &self,
        command: &str,
        commit: &str,
        limit: Duration,
        stop: &dyn Fn() -> bool,
    ) -> Result<Built, WorkError> {
        let commit = valid_commit(commit)?;
        let access = self.check()?;
        let sequence = self.sequence.fetch_add(1, Ordering::SeqCst);
        let unit = format!("sysemble-bisect-{}-{sequence}", self.of.job);
        let result_path = format!("/var/tmp/sysemble-jobs/{unit}.result");
        self.supervisor.awake.enter().map_err(WorkError::Failed)?;
        let built = self.build_unit(&access, &unit, &result_path, command, &commit, limit, stop);
        self.supervisor.awake.leave();
        built
    }

    fn remove(&self) -> Result<(), WorkError> {
        let access = self.check()?;
        let path = self.work_root.join(format!("{BISECT_DIR}/{}", self.of.job));
        let removed = self.capture(
            &access,
            vec![
                "rm".to_string(),
                "-rf".to_string(),
                path.to_string_lossy().to_string(),
            ],
        )?;
        if removed.exit_code != 0 {
            return Err(WorkError::Failed(Self::output(&removed)));
        }
        Ok(())
    }
}

impl GuestWorkbench {
    #[allow(clippy::too_many_arguments)]
    fn build_unit(
        &self,
        access: &WorkspaceAccess,
        unit: &str,
        result_path: &str,
        command: &str,
        commit: &str,
        limit: Duration,
        stop: &dyn Fn() -> bool,
    ) -> Result<Built, WorkError> {
        let source = self.source();
        let script = "cd \"$1\" || exit 125; exec sh -c \"$2\" 2>&1".to_string();
        let spec = UnitSpec {
            unit: unit.to_string(),
            argv: vec![
                "sh".to_string(),
                "-c".to_string(),
                script,
                "sh".to_string(),
                source.to_string_lossy().to_string(),
                command.to_string(),
            ],
            env: BTreeMap::from([("SYSEMBLE_BISECT_COMMIT".to_string(), commit.to_string())]),
            guest_out: format!("/var/tmp/sysemble-jobs/{unit}.out"),
            guest_err: format!("/var/tmp/sysemble-jobs/{unit}.err"),
            guest_result: result_path.to_string(),
        };
        let started = Instant::now();
        self.supervisor
            .config
            .executor
            .start_unit(access, &spec)
            .map_err(exec_to_work)?;
        let mut timed_out = false;
        let mut stopped = false;
        let exit;
        loop {
            if stop() {
                stopped = true;
                self.supervisor
                    .config
                    .executor
                    .cancel_unit(access, unit)
                    .map_err(exec_to_work)?;
                exit = None;
                break;
            }
            if started.elapsed() >= limit {
                timed_out = true;
                self.supervisor
                    .config
                    .executor
                    .cancel_unit(access, unit)
                    .map_err(exec_to_work)?;
                exit = None;
                break;
            }
            let status = self
                .supervisor
                .config
                .executor
                .unit_status(access, unit)
                .map_err(exec_to_work)?;
            if !status.running {
                let exit_code = match status.exit_code {
                    Some(code) if code < 128 && status.result != "signal" => Some(code),
                    _ => self
                        .supervisor
                        .config
                        .executor
                        .unit_result(access, result_path)
                        .map_err(exec_to_work)?
                        .map(|result| result.exit_code),
                };
                exit = exit_code;
                break;
            }
            std::thread::sleep(WAIT_STEP);
        }
        let logs = self
            .supervisor
            .config
            .executor
            .unit_logs(
                access,
                unit,
                &UnitLogPaths {
                    stdout: format!("/var/tmp/sysemble-jobs/{unit}.out"),
                    stderr: format!("/var/tmp/sysemble-jobs/{unit}.err"),
                },
                None,
            )
            .map_err(exec_to_work)?;
        let mut output = logs.stdout;
        output.extend_from_slice(&logs.stderr);
        Ok(Built {
            exit,
            ms: started.elapsed().as_millis() as u64,
            tail: tail_of(&output),
            timed_out,
            stopped,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::exec::local::LocalExecutor;
    use crate::supervisor::record::{OwnershipRecord, WorkspacePaths};
    use crate::supervisor::SupervisorConfig;
    use std::process::Command;

    struct Bench {
        _home: PathBuf,
        root: PathBuf,
        repo: PathBuf,
        bench: GuestWorkbench,
        executor: Arc<LocalExecutor>,
        good: String,
        bad: String,
    }

    impl Drop for Bench {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    fn git(repo: &Path, args: &[&str]) -> String {
        let output = Command::new("git")
            .arg("-C")
            .arg(repo)
            .args(args)
            .output()
            .expect("run git");
        assert!(
            output.status.success(),
            "git {:?}: {}",
            args,
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).trim().to_string()
    }

    fn setup() -> Bench {
        let root = std::env::temp_dir().join(format!(
            "sysemble-bisect-guest-{}-{}",
            std::process::id(),
            ORDER.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let repo = root.join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        git(&repo, &["init", "-q"]);
        git(&repo, &["config", "user.email", "a@example.invalid"]);
        git(&repo, &["config", "user.name", "A"]);
        std::fs::write(repo.join("file"), "one\n").unwrap();
        git(&repo, &["add", "file"]);
        git(&repo, &["commit", "-q", "-m", "first"]);
        let good = git(&repo, &["rev-parse", "HEAD"]);
        std::fs::write(repo.join("file"), "two\n").unwrap();
        git(&repo, &["add", "file"]);
        git(&repo, &["commit", "-q", "-m", &"x".repeat(300)]);
        let bad = git(&repo, &["rev-parse", "HEAD"]);

        let home = root.join("home");
        let executor = Arc::new(LocalExecutor::new());
        let mut config = SupervisorConfig::new(&home);
        config.executor = Arc::clone(&executor) as Arc<dyn crate::exec::Executor>;
        let supervisor = Supervisor::new(config).unwrap();
        let access = WorkspaceAccess {
            name: "dev".to_string(),
            address: String::new(),
            connector: None,
            user: String::new(),
            port: 0,
            key: PathBuf::new(),
            known_hosts: PathBuf::new(),
            control_dir: root.join("control"),
            logs_dir: root.join("logs"),
        };
        let of = BisectOf {
            workspace: "dev".to_string(),
            job: "j1".to_string(),
            shared_root: repo.clone(),
            actor: sysemble_api::Actor::Agent,
        };
        let bench = GuestWorkbench::for_test(supervisor, of, access, repo.clone());
        Bench {
            _home: home,
            root,
            repo,
            bench,
            executor,
            good,
            bad,
        }
    }

    static ORDER: AtomicU64 = AtomicU64::new(0);

    #[test]
    fn prepare_resolve_line_subject_checkout_and_remove() {
        let b = setup();
        b.bench.prepare().unwrap();
        let source = b.repo.join(source_below("j1"));
        assert!(source.join(".git").exists());
        assert_eq!(
            std::fs::read_to_string(b.repo.join(".sysemble/.gitignore")).unwrap(),
            "*\n"
        );
        let second_checkout = source.join("left");
        std::fs::write(&second_checkout, "leftover").unwrap();
        b.bench.prepare().unwrap();
        assert!(!source.join("left").exists());

        assert_eq!(
            b.bench.resolve(&b.good).unwrap().as_deref(),
            Some(b.good.as_str())
        );
        assert_eq!(
            b.bench.resolve(&b.bad[..7]).unwrap().as_deref(),
            Some(b.bad.as_str())
        );
        assert_eq!(b.bench.resolve("no-such-thing").unwrap(), None);
        assert!(b.bench.is_ancestor(&b.good, &b.bad).unwrap());
        assert!(!b.bench.is_ancestor(&b.bad, &b.good).unwrap());
        let line = b.bench.first_parent_line(&b.good, &b.bad, 10).unwrap();
        assert_eq!(line, vec![b.bad.clone()]);
        assert_eq!(
            b.bench.first_parent(&b.bad).unwrap().as_deref(),
            Some(b.good.as_str())
        );
        assert_eq!(b.bench.first_parent(&b.good).unwrap(), None);
        assert_eq!(b.bench.subject(&b.bad).unwrap().chars().count(), 200);

        b.bench.check_out(&b.good).unwrap().unwrap();
        assert_eq!(
            std::fs::read_to_string(source.join("file")).unwrap(),
            "one\n"
        );
        std::fs::create_dir_all(source.join("out")).unwrap();
        std::fs::write(source.join("out/ignored"), "x").unwrap();
        // The clean step removes untracked and ignored files, too.
        b.bench.check_out(&b.bad).unwrap().unwrap();
        assert!(!source.join("out/ignored").exists());
        assert!(b.bench.check_out(&"f".repeat(40)).unwrap().is_err());

        b.bench.remove().unwrap();
        assert!(!b.repo.join(".sysemble/bisect/j1").exists());
    }

    #[test]
    fn build_reports_exit_output_environment_timeout_and_stop() {
        let b = setup();
        b.bench.prepare().unwrap();
        let built = b
            .bench
            .build(
                "printf 'commit=%s\\n' \"$SYSEMBLE_BISECT_COMMIT\"; exit 3",
                &b.bad,
                Duration::from_secs(10),
                &|| false,
            )
            .unwrap();
        assert_eq!(built.exit, Some(3));
        assert!(!built.timed_out);
        assert!(!built.stopped);
        assert!(built.tail.contains(&format!("commit={}", b.bad)));

        let timed = b
            .bench
            .build("sleep 5", &b.bad, Duration::from_millis(100), &|| false)
            .unwrap();
        assert!(timed.timed_out);
        assert_eq!(timed.exit, None);

        let stopped = b
            .bench
            .build("sleep 5", &b.bad, Duration::from_secs(10), &|| true)
            .unwrap();
        assert!(stopped.stopped);
        assert_eq!(stopped.exit, None);
    }

    #[test]
    fn a_workspace_that_is_not_running_fails_every_method_without_a_command() {
        // Design 0015 §7.4: the workspace may be stopped between two steps.
        // Each thing done in it then fails (the job ends with that error,
        // §7.3); nothing is run, and it is not taken for the user's control.
        let b = setup();
        let stopped = GuestWorkbench::new(
            Arc::clone(&b.bench.supervisor),
            BisectOf {
                workspace: "dev".to_string(),
                job: "j2".to_string(),
                shared_root: b.repo.clone(),
                actor: sysemble_api::Actor::Agent,
            },
        );
        let before = b.executor.calls().len();
        let commit = "a".repeat(40);
        let not_user = |method: &str, result: Result<(), WorkError>| {
            assert!(
                matches!(
                    result,
                    Err(WorkError::Failed(_)) | Err(WorkError::Unreachable(_))
                ),
                "{method}: {result:?}"
            );
        };
        not_user("prepare", stopped.prepare());
        not_user("resolve", stopped.resolve("main").map(|_| ()));
        not_user(
            "is_ancestor",
            stopped.is_ancestor(&commit, &commit).map(|_| ()),
        );
        not_user(
            "first_parent_line",
            stopped.first_parent_line(&commit, &commit, 1).map(|_| ()),
        );
        not_user("first_parent", stopped.first_parent(&commit).map(|_| ()));
        not_user("subject", stopped.subject(&commit).map(|_| ()));
        not_user("check_out", stopped.check_out(&commit).map(|_| ()));
        not_user(
            "build",
            stopped
                .build("true", &commit, Duration::from_secs(1), &|| false)
                .map(|_| ()),
        );
        not_user("remove", stopped.remove());
        assert_eq!(b.executor.calls().len(), before);
    }

    #[test]
    fn every_method_refuses_while_the_user_controls_the_workspace() {
        let b = setup();
        WorkspacePaths::new(b._home.as_path(), "dev")
            .write_ownership(&OwnershipRecord {
                owner: "user".to_string(),
                since: String::new(),
                session: String::new(),
            })
            .unwrap();
        let before = b.executor.calls().len();
        let commit = "a".repeat(40);
        assert!(matches!(b.bench.prepare(), Err(WorkError::UserInControl)));
        assert!(matches!(
            b.bench.resolve("main"),
            Err(WorkError::UserInControl)
        ));
        assert!(matches!(
            b.bench.is_ancestor(&commit, &commit),
            Err(WorkError::UserInControl)
        ));
        assert!(matches!(
            b.bench.first_parent_line(&commit, &commit, 1),
            Err(WorkError::UserInControl)
        ));
        assert!(matches!(
            b.bench.first_parent(&commit),
            Err(WorkError::UserInControl)
        ));
        assert!(matches!(
            b.bench.subject(&commit),
            Err(WorkError::UserInControl)
        ));
        assert!(matches!(
            b.bench.check_out(&commit),
            Err(WorkError::UserInControl)
        ));
        assert!(matches!(
            b.bench.build("true", &commit, Duration::ZERO, &|| false),
            Err(WorkError::UserInControl)
        ));
        assert!(matches!(b.bench.remove(), Err(WorkError::UserInControl)));
        assert_eq!(b.executor.calls().len(), before);
    }

    #[test]
    fn first_parent_line_skips_side_branches_and_honors_max() {
        let b = setup();
        let branch = git(&b.repo, &["rev-parse", "--abbrev-ref", "HEAD"]);
        let mut third = String::new();
        for number in 3..=4 {
            std::fs::write(b.repo.join("file"), format!("{number}\n")).unwrap();
            git(&b.repo, &["add", "file"]);
            git(
                &b.repo,
                &["commit", "-q", "-m", &format!("commit {number}")],
            );
            if number == 3 {
                third = git(&b.repo, &["rev-parse", "HEAD"]);
            }
        }
        let fourth = git(&b.repo, &["rev-parse", "HEAD"]);
        b.bench.prepare().unwrap();
        let line = b.bench.first_parent_line(&b.good, &fourth, 10).unwrap();
        assert_eq!(line, vec![fourth.clone(), third.clone(), b.bad.clone()]);
        let short = b.bench.first_parent_line(&b.good, &fourth, 2).unwrap();
        assert_eq!(short, vec![fourth, third]);

        git(&b.repo, &["checkout", "-q", "-b", "side", &b.good]);
        std::fs::write(b.repo.join("side"), "side\n").unwrap();
        git(&b.repo, &["add", "side"]);
        git(&b.repo, &["commit", "-q", "-m", "side"]);
        let side = git(&b.repo, &["rev-parse", "HEAD"]);
        git(&b.repo, &["checkout", "-q", &branch]);
        git(
            &b.repo,
            &["merge", "-q", "--no-ff", "-m", "merge side", "side"],
        );
        let merged = git(&b.repo, &["rev-parse", "HEAD"]);
        let line = b.bench.first_parent_line(&b.good, &merged, 100).unwrap();
        assert!(line.contains(&merged));
        assert!(!line.contains(&side), "side commit must not be on the line");
        assert_eq!(line.last(), Some(&b.bad));
    }
}
