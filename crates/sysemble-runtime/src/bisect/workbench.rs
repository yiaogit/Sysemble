//! What a bisection needs from the workspace (design 0015 §3).
//!
//! Everything here happens in the workspace, as its login user, through the
//! executor: the runtime never runs `git` on the host against the shared
//! directory (contract L12). What comes back is the workspace's word: commit
//! ids are checked to be object names and then used only as labels and as
//! one argument of a command, never as a path; subjects are clipped and
//! shown as they are.

use std::path::PathBuf;
use std::time::Duration;

use sysemble_api::{is_commit_id, Actor, ApiError, ErrorCode, BISECT_BUILD_OUTPUT_MAX, BISECT_DIR};

/// The longest subject kept, in characters (contract N13).
pub const SUBJECT_MAX_CHARS: usize = 200;

/// The source directory of a bisection, relative to the shared root (and
/// to `/work` in the workspace): `.sysemble/bisect/<job>/src`.
pub fn source_below(job: &str) -> String {
    format!("{BISECT_DIR}/{job}/src")
}

/// The bisection a workbench serves.
#[derive(Debug, Clone)]
pub struct BisectOf {
    pub workspace: String,
    pub job: String,
    /// The workspace's shared directory on the host (`/work` inside).
    pub shared_root: PathBuf,
    /// Who started the bisection: the control checks are made as them.
    pub actor: Actor,
}

/// Makes the workbench of a bisection. The runtime's own makes one that
/// works in the workspace; tests put a stand-in in the supervisor's
/// configuration.
pub trait MakeWorkbench: Send + Sync + 'static {
    fn make(&self, of: &BisectOf) -> Box<dyn Workbench>;
}

/// How a build went.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Built {
    /// The exit code; `None` when it ran out of time, was ended by a
    /// signal, or was stopped.
    pub exit: Option<i32>,
    pub ms: u64,
    /// The last [`BISECT_BUILD_OUTPUT_MAX`] bytes of what it printed, both
    /// streams together, decoded leniently.
    pub tail: String,
    /// It ran out of its time.
    pub timed_out: bool,
    /// It was stopped because the job was cancelled.
    pub stopped: bool,
}

impl Built {
    /// Whether the build gave something to judge.
    pub fn succeeded(&self) -> bool {
        self.exit == Some(0) && !self.timed_out && !self.stopped
    }
}

/// Why the workspace could not do what was asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkError {
    /// The user controls the workspace: nothing more is done in it.
    UserInControl,
    /// The workspace could not be reached.
    Unreachable(String),
    /// It answered, but not with what the command prints.
    Malformed(String),
    /// Anything else.
    Failed(String),
}

impl WorkError {
    pub fn into_api(self, workspace: &str) -> ApiError {
        match self {
            WorkError::UserInControl => ApiError::new(
                ErrorCode::SysembleUserInControl,
                format!("workspace `{workspace}` is controlled by the user"),
            ),
            WorkError::Unreachable(message) => ApiError::new(
                ErrorCode::SysembleGuestUnreachable,
                format!("workspace `{workspace}` could not be reached: {message}"),
            ),
            WorkError::Malformed(message) => ApiError::internal(format!(
                "the answer of workspace `{workspace}` is not what was asked for: {message}"
            )),
            WorkError::Failed(message) => {
                ApiError::internal(format!("in workspace `{workspace}`: {message}"))
            }
        }
    }
}

/// What a bisection does in the workspace. One value serves one bisection
/// and knows its source directory (`/work/` + [`source_below`]). Before
/// each call it checks that the user does not control the workspace, as
/// the agent that started the bisection (design 0015 §3, §7.2).
pub trait Workbench {
    /// Make the source directory afresh: `/work/.sysemble/.gitignore`
    /// holding `*`, then a clone of `/work` that shares its objects and has
    /// nothing checked out (§3.1).
    fn prepare(&self) -> Result<(), WorkError>;

    /// The commit `rev` names, or `None` when `git` does not know it as a
    /// commit (§3.2). The id is checked with [`commit_id`].
    fn resolve(&self, rev: &str) -> Result<Option<String>, WorkError>;

    /// Whether `ancestor` is an ancestor of `descendant` (a commit is its
    /// own ancestor).
    fn is_ancestor(&self, ancestor: &str, descendant: &str) -> Result<bool, WorkError>;

    /// The commits after `good` up to and including `bad` along the first
    /// parents, newest first, at most `max` of them (§3.2).
    fn first_parent_line(
        &self,
        good: &str,
        bad: &str,
        max: usize,
    ) -> Result<Vec<String>, WorkError>;

    /// The first parent of `commit`; `None` for a commit without parents.
    fn first_parent(&self, commit: &str) -> Result<Option<String>, WorkError>;

    /// The first line of the commit's message, clipped with [`subject_of`].
    fn subject(&self, commit: &str) -> Result<String, WorkError>;

    /// Check `commit` out into the source directory and remove everything
    /// else in it, ignored files included (§3.3). `Ok(Err(output))` is a
    /// check-out that did not work, with what `git` said: the step is
    /// skipped.
    fn check_out(&self, commit: &str) -> Result<Result<(), String>, WorkError>;

    /// Run the build command with `sh -c` in the source directory, with
    /// `SYSEMBLE_BISECT_COMMIT` set to `commit`, for at most `limit`;
    /// `stop` is asked about once a second and, when it says yes, the build
    /// is stopped (§3.3).
    fn build(
        &self,
        command: &str,
        commit: &str,
        limit: Duration,
        stop: &dyn Fn() -> bool,
    ) -> Result<Built, WorkError>;

    /// Remove this bisection's directory, `/work/.sysemble/bisect/<job>`.
    fn remove(&self) -> Result<(), WorkError>;
}

/// A commit id as the workspace printed it: one line holding a full object
/// name in lower case.
pub fn commit_id(text: &str) -> Result<String, WorkError> {
    let line = text.strip_suffix('\n').unwrap_or(text);
    if is_commit_id(line) {
        Ok(line.to_string())
    } else {
        let shown: String = line.chars().take(80).collect();
        Err(WorkError::Malformed(format!(
            "`{shown}` is not a commit id"
        )))
    }
}

/// The first line of `message`, decoded leniently and clipped to
/// [`SUBJECT_MAX_CHARS`] characters.
pub fn subject_of(message: &[u8]) -> String {
    let text = String::from_utf8_lossy(message);
    let line = text.lines().next().unwrap_or("");
    line.chars().take(SUBJECT_MAX_CHARS).collect()
}

/// The end of `output`: its last [`BISECT_BUILD_OUTPUT_MAX`] bytes, decoded
/// leniently, starting at a character.
pub fn tail_of(output: &[u8]) -> String {
    let start = output.len().saturating_sub(BISECT_BUILD_OUTPUT_MAX);
    let text = String::from_utf8_lossy(&output[start..]);
    // A cut in the middle of a character leaves one replacement character
    // at the front; it says nothing, so it goes.
    text.strip_prefix('\u{FFFD}').unwrap_or(&text).to_string()
}

/// `tail` with `line` added at its end, the whole still within
/// [`BISECT_BUILD_OUTPUT_MAX`] bytes (the front is dropped if need be).
pub fn tail_with(tail: &str, line: &str) -> String {
    let mut joined = String::with_capacity(tail.len() + line.len() + 1);
    joined.push_str(tail);
    if !joined.is_empty() && !joined.ends_with('\n') {
        joined.push('\n');
    }
    joined.push_str(line);
    tail_of(joined.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_commit_id_is_one_full_lower_case_object_name() {
        let id = "a".repeat(40);
        assert_eq!(commit_id(&format!("{id}\n")).unwrap(), id);
        assert_eq!(commit_id(&"b".repeat(64)).unwrap(), "b".repeat(64));
        for bad in [
            "",
            "abc",
            &"A".repeat(40),
            &format!("{id}\n{id}"),
            &format!("{id} x"),
        ] {
            assert!(
                matches!(commit_id(bad), Err(WorkError::Malformed(_))),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn a_subject_is_the_first_line_and_at_most_two_hundred_characters() {
        assert_eq!(subject_of(b"fix it\n\nbecause"), "fix it");
        assert_eq!(subject_of(b""), "");
        let long = "\u{4e2d}".repeat(300);
        assert_eq!(subject_of(long.as_bytes()).chars().count(), 200);
        assert_eq!(subject_of(b"bad \xff byte"), "bad \u{FFFD} byte");
    }

    #[test]
    fn a_tail_keeps_the_last_bytes_and_starts_at_a_character() {
        assert_eq!(tail_of(b"short"), "short");
        let long = format!("x{}", "\u{4e2d}".repeat(BISECT_BUILD_OUTPUT_MAX));
        let tail = tail_of(long.as_bytes());
        assert!(tail.len() <= BISECT_BUILD_OUTPUT_MAX);
        assert!(tail.chars().all(|c| c == '\u{4e2d}'));
        let added = tail_with(&"y".repeat(BISECT_BUILD_OUTPUT_MAX), "[sysemble] gone");
        assert!(added.len() <= BISECT_BUILD_OUTPUT_MAX);
        assert!(added.ends_with("\n[sysemble] gone"));
        assert_eq!(tail_with("", "only"), "only");
    }

    #[test]
    fn the_source_directory_is_below_the_bisect_directory() {
        assert_eq!(source_below("j12"), ".sysemble/bisect/j12/src");
    }
}
