//! One shared directory: a virtiofsd without root, and what QEMU needs to
//! offer it to the guest (design 0037 §5).
//!
//! The two programs are joined by a connection made here, before either of them
//! runs: virtiofsd gets the listening end, QEMU the connected one, and the name
//! it was made under is gone again by then.

use std::ffi::OsString;
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use crate::error::HelperError;
use crate::sys::{self, os, ManagedChild, Programs};

pub const REPO_TAG: &str = "sysemble-repo";
pub const CONTROL_TAG: &str = "sysemble-control";

/// How long virtiofsd may take to answer; it needs a few milliseconds.
const PATIENCE: Duration = Duration::from_secs(5);

#[derive(Debug)]
pub struct Share {
    tag: &'static str,
    sandbox: Sandbox,
    daemon: ManagedChild,
    /// QEMU's end, until QEMU has it.
    connection: Option<UnixStream>,
}

/// virtiofsd's own isolation: namespaces of its own, in which the shared
/// directory is all there is; or nothing beyond the user's permissions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sandbox {
    Namespace,
    None,
}

/// The first virtiofsd that can make the files of every user of the guest
/// belong to one user of the host. Ubuntu 24.04 has 1.10.
pub const OLDEST: (u32, u32) = (1, 13);

/// Why virtiofsd is not serving.
enum Trouble {
    /// It ended by itself; the text is what it said.
    Ended(String),
    Other(String),
}

impl Share {
    /// Files made by any user of the guest belong to the user who runs the
    /// helper. `read_only` is enforced here, on the host's side.
    pub fn start(
        tag: &'static str,
        directory: &Path,
        read_only: bool,
        programs: &Programs,
        log: &Path,
    ) -> Result<Self, HelperError> {
        let program = programs.virtiofsd.as_deref().ok_or_else(missing)?;
        let attempt = |sandbox| Self::attempt(tag, directory, read_only, program, log, sandbox);
        let failed = |why: &str| {
            HelperError::vm(format!(
                "virtiofsd cannot share {} ({tag}): {why}",
                directory.display()
            ))
        };
        let why = match attempt(Sandbox::Namespace) {
            Ok(share) => return Ok(share),
            Err(Trouble::Other(why)) => return Err(failed(&why)),
            Err(Trouble::Ended(why)) => why,
        };
        // Some systems let no ordinary user make a user namespace, and there is
        // more than one way to forbid it, so what counts is the attempt. If the
        // sandbox was not the reason, this fails as well, and says why.
        let share =
            attempt(Sandbox::None).map_err(|(Trouble::Ended(why) | Trouble::Other(why))| {
                failed(&format!("{why}{}", hint(&why)))
            })?;
        sys::write_stderr(&format!(
            "share: {tag}: virtiofsd's sandbox does not work on this system, continuing without \
             it: {}",
            reason_in(&why)
        ));
        Ok(share)
    }

    fn attempt(
        tag: &'static str,
        directory: &Path,
        read_only: bool,
        program: &Path,
        log: &Path,
        sandbox: Sandbox,
    ) -> Result<Self, Trouble> {
        let cannot = |what: &str, error| Trouble::Other(format!("cannot {what}: {error}"));
        let (listener, connection) =
            connected_pair().map_err(|error| cannot("make a socket", error))?;
        let mut daemon = ManagedChild::spawn(
            program,
            &arguments(directory, read_only, sandbox, listener.as_raw_fd()),
            &[listener.as_raw_fd()],
            log,
        )
        .map_err(|error| cannot("start it", error))?;
        // From here on the end of virtiofsd is the end of the connection.
        drop(listener);
        match greet(&connection) {
            Ok(()) => Ok(Self {
                tag,
                sandbox,
                daemon,
                connection: Some(connection),
            }),
            Err(error) if is_timeout(&error) => Err(Trouble::Other(format!(
                "no answer within {PATIENCE:?}\n{}",
                daemon.log_tail()
            ))),
            Err(error) => match daemon.wait_for(Duration::from_secs(1)) {
                Some(status) => Err(Trouble::Ended(format!("{status}\n{}", daemon.log_tail()))),
                None => Err(cannot("talk to it", error)),
            },
        }
    }

    pub fn qemu_arguments(&self) -> Vec<OsString> {
        let Some(connection) = &self.connection else {
            return Vec::new();
        };
        let (tag, fd) = (self.tag, connection.as_raw_fd());
        vec![
            os("-chardev"),
            os(format!("socket,id={tag},fd={fd}")),
            os("-device"),
            os(format!("vhost-user-fs-pci,chardev={tag},tag={tag}")),
        ]
    }

    pub fn inherited(&self) -> Vec<RawFd> {
        self.connection.iter().map(AsRawFd::as_raw_fd).collect()
    }

    /// QEMU has its end now. As long as another copy is open, virtiofsd does not
    /// notice when QEMU ends.
    pub fn handed_over(&mut self) {
        self.connection = None;
    }

    /// What there is to say about it though it works.
    pub fn warning(&self) -> Option<&'static str> {
        (self.sandbox == Sandbox::None).then_some(
            "virtiofsd shares directories with the guest without its sandbox, which this system \
             does not allow: only the permissions of this user limit what it can reach",
        )
    }

    /// Why the share no longer works, if it does not. Never blocks.
    pub fn failure(&mut self) -> Option<String> {
        let status = self.daemon.poll()?;
        let log = self.daemon.log_tail();
        let mut why = format!(
            "the shared directory {} is gone: virtiofsd ended ({status})",
            self.tag
        );
        if !log.is_empty() {
            why.push_str(": ");
            why.push_str(reason_in(&log));
        }
        Some(why)
    }

    /// virtiofsd leaves by itself when QEMU has.
    pub fn end(&mut self, grace: Duration) {
        self.connection = None;
        self.daemon.end(grace);
    }
}

/// The same words whether it is noticed before the start or during it.
pub fn missing() -> HelperError {
    HelperError::environment(
        "virtiofsd is not installed (it shares the repository and the control directory)",
    )
}

/// What to add to the words of a virtiofsd that does not know an option of ours.
fn hint(said: &str) -> String {
    if said.contains("--translate-") {
        let (major, minor) = OLDEST;
        format!("\nThis virtiofsd is too old: {major}.{minor} or a later one is needed.")
    } else {
        String::new()
    }
}

fn arguments(directory: &Path, read_only: bool, sandbox: Sandbox, fd: RawFd) -> Vec<OsString> {
    // SAFETY: neither call can fail.
    let (uid, gid) = unsafe { (libc::getuid(), libc::getgid()) };
    let every = u32::MAX;
    let mut arguments = vec![
        os("--fd"),
        os(fd.to_string()),
        os("--shared-dir"),
        os(directory),
        os("--sandbox"),
        os(match sandbox {
            Sandbox::Namespace => "namespace",
            Sandbox::None => "none",
        }),
        // Without root every file is this user's, so a guest that asks for
        // another owner would get an error, and `chown` in a build script fail.
        os("--translate-uid"),
        os(format!("squash-guest:0:{uid}:{every}")),
        os("--translate-gid"),
        os(format!("squash-guest:0:{gid}:{every}")),
        // Below this it complains about not being root at every start, and the
        // last line of its log would be a wrong lead when it ends.
        os("--log-level"),
        os("error"),
    ];
    if read_only {
        arguments.push(os("--readonly"));
    }
    arguments
}

/// One line that says most. The last one can be a hint about backtraces.
fn reason_in(log: &str) -> &str {
    let mut lines = log.lines().rev();
    let last = lines.clone().next().unwrap_or_default();
    lines.find(|line| line.contains("ERROR")).unwrap_or(last)
}

/// A listening socket with one connection waiting in it. For a moment it has a
/// name, in a directory only this user can enter.
fn connected_pair() -> io::Result<(UnixListener, UnixStream)> {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let path = sys::socket_dir()?.join(format!(
        "fs-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    // Left by a helper with the same number that was killed right here.
    let _ = std::fs::remove_file(&path);
    let listener = UnixListener::bind(&path)?;
    let connection = UnixStream::connect(&path);
    std::fs::remove_file(&path)?;
    Ok((listener, connection?))
}

/// Ask what QEMU will ask first, too, `VHOST_USER_GET_FEATURES`; it changes
/// nothing. An answer means that virtiofsd is past its own preparations, which
/// is where it fails if it does.
fn greet(mut connection: &UnixStream) -> io::Result<()> {
    const GET_FEATURES: u32 = 1;
    const PROTOCOL_VERSION: u32 = 1;
    const LENGTH: u32 = 0;
    let mut request = Vec::new();
    for field in [GET_FEATURES, PROTOCOL_VERSION, LENGTH] {
        request.extend_from_slice(&field.to_ne_bytes());
    }
    connection.set_read_timeout(Some(PATIENCE))?;
    connection.write_all(&request)?;
    // The same three fields and 64 bits of features.
    connection.read_exact(&mut [0; 20])?;
    // The setting belongs to the socket, not to this copy of it.
    connection.set_read_timeout(None)
}

fn is_timeout(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
    )
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::sys::tests::TempDir;
    use std::os::fd::FromRawFd;
    use std::path::PathBuf;

    /// A program that runs `prologue` and then one of the ignored tests below,
    /// in a process of its own, with the arguments it was given in
    /// [`PRETEND`].
    pub(crate) fn pretend(directory: &Path, test: &str, prologue: &str) -> PathBuf {
        let path = directory.join(test.rsplit("::").next().expect("a name"));
        let itself = std::env::current_exe().expect("this program");
        let script = format!(
            "#!/bin/sh\n{prologue}\n{PRETEND}=\"$*\" exec '{}' --ignored --exact {test}\n",
            itself.display()
        );
        // Written by another process: were it open for writing here while another
        // test starts a child, running it would fail with "text file busy".
        let written = std::process::Command::new("/bin/sh")
            .args(["-c", "printf %s \"$2\" >\"$1\" && chmod 755 \"$1\"", "sh"])
            .arg(&path)
            .arg(&script)
            .status()
            .expect("a shell");
        assert!(written.success());
        path
    }

    pub(crate) const PRETEND: &str = "SYSEMBLE_VM_PRETEND_ARGUMENTS";
    /// Set for a virtiofsd that stays when QEMU is gone.
    pub(crate) const LINGER: &str = "SYSEMBLE_VM_PRETEND_LINGER";

    pub(crate) fn pretend_virtiofsd(directory: &Path, prologue: &str) -> PathBuf {
        pretend(
            directory,
            "share::tests::pretend_virtiofsd_process",
            prologue,
        )
    }

    /// The word after `name` in the arguments of a pretend program.
    pub(crate) fn word_after(name: &str) -> Option<String> {
        let arguments = std::env::var(PRETEND).ok()?;
        let mut words = arguments.split_whitespace();
        words.find(|word| *word == name)?;
        words.next().map(str::to_owned)
    }

    #[test]
    #[ignore = "a pretend program that other tests run"]
    fn pretend_virtiofsd_process() {
        let Some(fd) = word_after("--fd") else {
            return;
        };
        // SAFETY: the test that started this process handed the descriptor over.
        let listener = unsafe { UnixListener::from_raw_fd(fd.parse().expect("a number")) };
        let (mut connection, _) = listener.accept().expect("a connection");
        drop(listener);
        let mut request = [0; 12];
        while connection.read_exact(&mut request).is_ok() {
            let mut answer = request.to_vec();
            answer.extend_from_slice(&[0; 8]);
            connection.write_all(&answer).expect("a reader");
        }
        if std::env::var_os(LINGER).is_some() {
            std::thread::sleep(Duration::from_secs(60));
        }
    }

    fn programs(virtiofsd: PathBuf) -> Programs {
        Programs {
            virtiofsd: Some(virtiofsd),
            ..Programs::default()
        }
    }

    fn start(directory: &TempDir, prologue: &str) -> Result<Share, HelperError> {
        Share::start(
            REPO_TAG,
            &directory.0,
            false,
            &programs(pretend_virtiofsd(&directory.0, prologue)),
            &directory.0.join("log"),
        )
    }

    #[test]
    fn every_user_of_the_guest_becomes_the_user_of_the_helper() {
        // SAFETY: neither call can fail.
        let (uid, gid) = unsafe { (libc::getuid(), libc::getgid()) };
        let expected = [
            "--fd",
            "9",
            "--shared-dir",
            "/一, two",
            "--sandbox",
            "namespace",
            "--translate-uid",
            &format!("squash-guest:0:{uid}:4294967295"),
            "--translate-gid",
            &format!("squash-guest:0:{gid}:4294967295"),
            "--log-level",
            "error",
        ];
        let directory = Path::new("/一, two");
        assert_eq!(
            arguments(directory, false, Sandbox::Namespace, 9),
            expected.map(OsString::from)
        );
        let read_only = arguments(directory, true, Sandbox::None, 9);
        assert_eq!(read_only[5], "none");
        assert_eq!(read_only[12..], ["--readonly"].map(OsString::from));
    }

    #[test]
    fn qemu_gets_a_connected_descriptor_and_no_file_stays() {
        let directory = TempDir::new("share");
        let mut share = start(&directory, "").expect("a share");
        let fd = share.inherited()[0];
        assert_eq!(
            share.qemu_arguments(),
            [
                "-chardev",
                &format!("socket,id=sysemble-repo,fd={fd}"),
                "-device",
                "vhost-user-fs-pci,chardev=sysemble-repo,tag=sysemble-repo"
            ]
            .map(OsString::from)
        );
        assert_eq!(share.failure(), None);
        let ours = format!("fs-{}-", std::process::id());
        let sockets = sys::socket_dir().expect("a directory");
        for entry in std::fs::read_dir(sockets).expect("a directory") {
            let entry = entry.expect("an entry");
            let name = entry.file_name().to_string_lossy().into_owned();
            // Another test may be making one at this moment.
            std::thread::sleep(Duration::from_millis(50));
            assert!(!name.starts_with(&ours) || !entry.path().exists(), "{name}");
        }

        // Its last copy closed, virtiofsd leaves by itself.
        share.handed_over();
        assert!(share.inherited().is_empty());
        let status = share.daemon.wait_for(Duration::from_secs(10));
        assert!(status.expect("an end").success());
        share.end(Duration::ZERO);
        share.end(Duration::ZERO);
    }

    #[test]
    fn a_virtiofsd_that_dies_is_a_reason() {
        let directory = TempDir::new("share-dies");
        let mut share = start(&directory, "").expect("a share");
        // SAFETY: the child is not reaped yet, so the number is still its own.
        unsafe { libc::kill(share.daemon.id() as libc::pid_t, libc::SIGKILL) };
        assert!(share.daemon.wait_for(Duration::from_secs(10)).is_some());
        let why = share.failure().expect("a reason");
        assert!(
            why.contains("sysemble-repo") && why.contains("signal: 9"),
            "{why}"
        );
    }

    #[test]
    fn a_system_without_user_namespaces_gets_no_sandbox() {
        let directory = TempDir::new("share-sandbox");
        let refuse = "case \"$*\" in *'--sandbox namespace'*)
            echo 'Error entering sandbox: Unshare' >&2; exit 1;; esac";
        let mut share = start(&directory, refuse).expect("a share all the same");
        assert_eq!(share.failure(), None);
        let warning = share.warning().expect("a warning");
        assert!(warning.contains("without its sandbox"), "{warning}");
        let share = start(&directory, "").expect("a share");
        assert_eq!(share.warning(), None);
    }

    #[test]
    fn the_reason_is_the_last_error_or_the_last_line() {
        assert_eq!(reason_in(""), "");
        assert_eq!(reason_in("one\ntwo"), "two");
        let log = "[ERROR a] early\n[ERROR b] late\nthread panicked\nnote: run with";
        assert_eq!(reason_in(log), "[ERROR b] late");
    }

    /// What virtiofsd 1.10 says, which is in Ubuntu 24.04.
    #[test]
    fn a_virtiofsd_that_is_too_old_is_named_as_that() {
        let directory = TempDir::new("share-old");
        let refuse = "echo \"error: unexpected argument '--translate-uid' found\" >&2; exit 2";
        let programs = Programs {
            virtiofsd: Some(pretend_virtiofsd(&directory.0, refuse)),
            ..Programs::default()
        };
        let log = directory.0.join("virtiofsd.log");
        let error = Share::start(REPO_TAG, &directory.0, false, &programs, &log)
            .expect_err("no share")
            .to_string();
        assert!(error.contains("unexpected argument"), "{error}");
        assert!(error.contains("too old: 1.13 or a later one"), "{error}");
        assert_eq!(hint("Unshare(Os { code: 1 })"), "");
    }

    #[test]
    fn a_virtiofsd_that_cannot_serve_says_why() {
        let directory = TempDir::new("share-fails");
        let error = start(&directory, "echo 'no such option' >&2; exit 2").expect_err("no share");
        assert_eq!(error.code, 4);
        assert!(error.message.contains("no such option"), "{error}");
        assert!(error.message.contains("exit status: 2"), "{error}");

        let error = Share::start(
            CONTROL_TAG,
            &directory.0,
            false,
            &Programs::default(),
            &directory.0.join("log"),
        )
        .expect_err("no program");
        assert_eq!(error.code, 3);
        assert!(error.message.contains("virtiofsd"), "{error}");
    }
}
