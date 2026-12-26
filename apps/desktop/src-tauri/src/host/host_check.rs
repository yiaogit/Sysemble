//! Whether machines can start on this host at all, as the helper sees it
//! (`sysemble-vm probe`). On Linux that takes KVM and three programs of the
//! distribution, and a host without one of them is an ordinary one; on a Mac
//! it is never asked, the system has what it takes.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

/// How long an answer holds. The page looks every second or two; a user who
/// has just put something right should not wait long to see it.
const GOOD_FOR: Duration = Duration::from_secs(60);
const BAD_FOR: Duration = Duration::from_secs(5);
/// A probe takes a tenth of a second.
const PATIENCE: Duration = Duration::from_secs(10);

struct Answer {
    helper: PathBuf,
    at: Instant,
    problem: Option<String>,
}

#[derive(Default)]
pub struct HostCheck {
    last: Mutex<Option<Answer>>,
}

impl HostCheck {
    /// Why no machine can start here; `None` when one can, and also when the
    /// helper does not say.
    pub fn problem(&self, helper: &Path) -> Option<String> {
        if !cfg!(target_os = "linux") {
            return None;
        }
        let mut last = self.last.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(answer) = last.as_ref() {
            let holds = if answer.problem.is_some() {
                BAD_FOR
            } else {
                GOOD_FOR
            };
            if answer.helper == helper && answer.at.elapsed() < holds {
                return answer.problem.clone();
            }
        }
        let problem = ask(helper);
        *last = Some(Answer {
            helper: helper.to_path_buf(),
            at: Instant::now(),
            problem: problem.clone(),
        });
        problem
    }
}

fn ask(helper: &Path) -> Option<String> {
    let mut child = Command::new(helper)
        .args(["probe", "--json"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let deadline = Instant::now() + PATIENCE;
    while child.try_wait().ok()?.is_none() {
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let said = child.wait_with_output().ok()?;
    let said: serde_json::Value = serde_json::from_slice(&said.stdout).ok()?;
    if said["supported"] != false {
        return None;
    }
    Some(
        said["reason"]
            .as_str()
            .unwrap_or("the helper says that no machine can start on this host")
            .to_string(),
    )
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    struct Helper(PathBuf);

    impl Helper {
        fn new(tag: &str, says: &str) -> Self {
            let path = std::env::temp_dir()
                .join(format!("sysemble-host-check-{}-{tag}", std::process::id()));
            // Without its words it says nothing. That is how the loop below
            // sees that it can be started: another test's child may still
            // hold the file open for writing.
            let text =
                format!("#!/bin/sh\n[ \"$*\" = 'probe --json' ] || exit 0\ncat <<'E'\n{says}\nE\n");
            std::fs::write(&path, text).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
            while Command::new(&path).status().is_err() {
                std::thread::sleep(Duration::from_millis(5));
            }
            Self(path)
        }
    }

    impl Drop for Helper {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    #[test]
    fn the_reason_is_the_helpers_own() {
        let helper = Helper::new(
            "without",
            r#"{"supported": false, "reason": "cannot open /dev/kvm"}"#,
        );
        assert_eq!(
            HostCheck::default().problem(&helper.0).as_deref(),
            Some("cannot open /dev/kvm")
        );
    }

    #[test]
    fn a_host_is_fine_until_the_helper_says_otherwise() {
        for (tag, says) in [
            ("with", r#"{"supported": true, "reason": "ok"}"#),
            ("silent", ""),
            ("other", "not JSON"),
        ] {
            let helper = Helper::new(tag, says);
            assert_eq!(HostCheck::default().problem(&helper.0), None, "{tag}");
        }
        let missing = Path::new("/nonexistent/sysemble-vm");
        assert_eq!(HostCheck::default().problem(missing), None);
    }

    #[test]
    fn an_answer_holds_for_a_while_and_for_one_helper() {
        let check = HostCheck::default();
        let good = Helper::new("good", r#"{"supported": true}"#);
        let bad = Helper::new("bad", r#"{"supported": false, "reason": "no"}"#);
        assert_eq!(check.problem(&good.0), None);
        assert_eq!(check.problem(&bad.0).as_deref(), Some("no"));
        std::fs::write(&bad.0, "#!/bin/sh\n").unwrap();
        assert_eq!(check.problem(&bad.0).as_deref(), Some("no"));
    }
}
