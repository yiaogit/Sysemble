//! "Do not sleep" assertion while commands or jobs are active.

#[cfg(target_os = "macos")]
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard};

/// A held platform assertion. Dropping it releases the assertion.
pub trait SleepAssertion: Send {}

/// Platform hook; tests replace it with a counter.
pub trait SleepGuard: Send + Sync + 'static {
    fn acquire(&self) -> Result<Box<dyn SleepAssertion>, String>;
}

/// macOS: `caffeinate -i -w <this process>`; Linux: `systemd-inhibit`, see
/// `inhibit`; other hosts: no-op.
///
/// The assertion is tied to this process with `-w`: `caffeinate` then ends by
/// itself as soon as the process is gone. Dropping the assertion is not
/// enough on its own, because a process that is killed, or that exits while
/// a job still holds the assertion, never runs the drop, and the orphaned
/// `caffeinate` would keep the Mac awake until someone killed it by hand.
pub struct PlatformSleepGuard;

impl SleepGuard for PlatformSleepGuard {
    fn acquire(&self) -> Result<Box<dyn SleepAssertion>, String> {
        #[cfg(target_os = "macos")]
        {
            let child = spawn_caffeinate(std::process::id())
                .map_err(|error| format!("cannot start caffeinate: {error}"))?;
            Ok(Box::new(Caffeinate(child)))
        }
        #[cfg(target_os = "linux")]
        {
            Ok(inhibit::hold())
        }
        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        {
            Ok(Box::new(NoopAssertion))
        }
    }
}

/// Arguments for a `caffeinate` that prevents idle sleep for as long as the
/// process `owner` exists, and no longer.
#[cfg(any(target_os = "macos", test))]
fn caffeinate_args(owner: u32) -> Vec<String> {
    vec!["-i".to_string(), "-w".to_string(), owner.to_string()]
}

#[cfg(target_os = "macos")]
fn spawn_caffeinate(owner: u32) -> std::io::Result<Child> {
    Command::new("caffeinate")
        .args(caffeinate_args(owner))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
}

#[cfg(target_os = "macos")]
struct Caffeinate(Child);

#[cfg(target_os = "macos")]
impl SleepAssertion for Caffeinate {}

#[cfg(target_os = "macos")]
impl Drop for Caffeinate {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[cfg(not(target_os = "macos"))]
struct NoopAssertion;
#[cfg(not(target_os = "macos"))]
impl SleepAssertion for NoopAssertion {}

/// A lock of systemd's logind, which `systemd-inhibit` holds for as long as the
/// command it is given runs. That command is a `cat` reading a pipe whose other
/// end is in this process alone, so it ends when the assertion is dropped, and
/// also when this process is killed, where nothing is dropped.
///
/// A host where the lock cannot be had still does its work: that is a note,
/// once, and never an error, because an error here fails the command.
#[cfg(target_os = "linux")]
mod inhibit {
    use std::ffi::OsStr;
    use std::process::{Child, Command, Stdio};
    use std::sync::Once;

    use super::{NoopAssertion, SleepAssertion};

    const PROGRAM: &str = "systemd-inhibit";

    pub(super) fn hold() -> Box<dyn SleepAssertion> {
        let what = what(&std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default());
        match spawn(OsStr::new(PROGRAM), what) {
            Ok(child) => Box::new(Inhibitor { child, what }),
            Err(error) => {
                note(&format!("cannot start {PROGRAM}: {error}"));
                Box::new(NoopAssertion)
            }
        }
    }

    /// The lock that keeps the desktop named by `XDG_CURRENT_DESKTOP` from
    /// suspending by itself.
    ///
    /// `idle` is the one made for it. logind and KDE's power management heed
    /// it, and a suspend the user asks for goes ahead. (KDE also leaves the
    /// screen on and unlocked until the user locks it.)
    ///
    /// GNOME's power management does not look at logind's locks. It calls
    /// logind's Suspend, which only `sleep` refuses, and before systemd 257 not
    /// even that when the same user holds the lock. The user's own request from
    /// the menu then needs a password or is refused; closing the lid is not
    /// affected.
    fn what(desktop: &str) -> &'static str {
        if desktop.split(':').any(|name| name == "GNOME") {
            "sleep"
        } else {
            "idle"
        }
    }

    fn spawn(program: &OsStr, what: &str) -> std::io::Result<Child> {
        Command::new(program)
            .arg(format!("--what={what}"))
            .args(["--who=Sysemble", "--why=Commands or jobs are running"])
            .args(["--mode=block", "cat"])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
    }

    struct Inhibitor {
        child: Child,
        what: &'static str,
    }

    impl SleepAssertion for Inhibitor {}

    impl Drop for Inhibitor {
        fn drop(&mut self) {
            if let Ok(Some(status)) = self.child.try_wait() {
                note(&format!(
                    "{PROGRAM} ended by itself ({status}); `{PROGRAM} --what={} true` says why",
                    self.what
                ));
            }
            // `cat` ends with the pipe. The lock ends with `systemd-inhibit`,
            // which may still be waiting for logind: it is not waited for.
            drop(self.child.stdin.take());
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }

    /// Say once in this process's life that the host may fall asleep.
    fn note(why: &str) {
        static SAID: Once = Once::new();
        SAID.call_once(|| {
            eprintln!(
                "sysemble-runtime: the host may go to sleep while commands or jobs are running: {why}"
            );
        });
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::path::{Path, PathBuf};
        use std::time::{Duration, Instant};

        /// Names the stand-in program to the process that plays the runtime.
        const OWNER_ENV: &str = "SYSEMBLE_TEST_INHIBIT_OWNER";

        struct TempDir(PathBuf);
        impl TempDir {
            fn new(tag: &str) -> Self {
                let path = std::env::temp_dir()
                    .join(format!("sysemble-inhibit-{}-{tag}", std::process::id()));
                let _ = std::fs::remove_dir_all(&path);
                std::fs::create_dir_all(&path).unwrap();
                Self(path)
            }
        }
        impl Drop for TempDir {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }

        /// A `systemd-inhibit` without logind: like the real one it runs the
        /// command in a child and waits for it. It writes down what it was
        /// asked for and both process ids.
        fn stand_in(dir: &Path) -> PathBuf {
            let program = dir.join(PROGRAM);
            let script = "#!/bin/sh\n\
                 for option; do case $option in --*) echo \"$option\"; shift ;; esac; done \
                 > \"$0.options\"\n\
                 exec 3<&0\n\
                 \"$@\" <&3 3<&- &\n\
                 echo \"$$ $!\" > \"$0.new\" && mv \"$0.new\" \"$0.pids\"\n\
                 wait $!\n";
            // Written by a child: with the file open for writing here, a child
            // of another test could keep it from being run (ETXTBSY).
            let status = Command::new("sh")
                .args(["-c", "printf %s \"$2\" > \"$1\" && chmod 755 \"$1\"", "sh"])
                .arg(&program)
                .arg(script)
                .status()
                .unwrap();
            assert!(status.success());
            program
        }

        fn held_by(program: &Path) -> Inhibitor {
            Inhibitor {
                child: spawn(program.as_os_str(), "idle").unwrap(),
                what: "idle",
            }
        }

        fn until<T>(what: &str, mut found: impl FnMut() -> Option<T>) -> T {
            let deadline = Instant::now() + Duration::from_secs(20);
            loop {
                if let Some(found) = found() {
                    return found;
                }
                assert!(Instant::now() < deadline, "timed out: {what}");
                std::thread::sleep(Duration::from_millis(10));
            }
        }

        fn pids(program: &Path) -> Vec<u32> {
            let path = program.with_file_name(format!("{PROGRAM}.pids"));
            until("the stand-in is running", || {
                let text = std::fs::read_to_string(&path).ok()?;
                Some(
                    text.split_whitespace()
                        .map(|pid| pid.parse().unwrap())
                        .collect(),
                )
            })
        }

        /// Whether the process is there and is not only waiting to be reaped
        /// by whoever adopted it.
        fn runs(pid: u32) -> bool {
            std::fs::read_to_string(format!("/proc/{pid}/stat"))
                .is_ok_and(|stat| !stat.rsplit(')').next().unwrap_or("").starts_with(" Z"))
        }

        #[test]
        fn the_lock_that_works_depends_on_the_desktop() {
            for desktop in ["GNOME", "ubuntu:GNOME", "GNOME-Classic:GNOME"] {
                assert_eq!(what(desktop), "sleep", "{desktop}");
            }
            for desktop in ["", "KDE", "sway", "XFCE"] {
                assert_eq!(what(desktop), "idle", "{desktop}");
            }
        }

        #[test]
        fn a_dropped_assertion_leaves_neither_the_lock_nor_its_command() {
            let dir = TempDir::new("drop");
            let program = stand_in(&dir.0);
            let held = held_by(&program);
            let pids = pids(&program);
            assert_eq!(pids.len(), 2);
            assert!(pids.iter().all(|pid| runs(*pid)), "{pids:?}");
            let options =
                std::fs::read_to_string(program.with_file_name(format!("{PROGRAM}.options")));
            assert_eq!(
                options.unwrap(),
                "--what=idle\n--who=Sysemble\n--why=Commands or jobs are running\n--mode=block\n"
            );
            drop(held);
            assert!(!runs(pids[0]), "systemd-inhibit outlived the assertion");
            until("the command ends with the assertion", || {
                (!runs(pids[1])).then_some(())
            });
        }

        /// The runtime is played by this same test in a process of its own,
        /// which is killed the way a crash or the system would do it.
        #[test]
        fn the_lock_goes_when_its_owner_is_killed() {
            if let Some(program) = std::env::var_os(OWNER_ENV) {
                let _held = held_by(Path::new(&program));
                std::thread::sleep(Duration::from_secs(60));
                return;
            }
            let dir = TempDir::new("killed");
            let program = stand_in(&dir.0);
            let module = module_path!().split_once("::").unwrap().1;
            let mut owner = Command::new(std::env::current_exe().unwrap())
                .arg("--exact")
                .arg(format!("{module}::the_lock_goes_when_its_owner_is_killed"))
                .env(OWNER_ENV, &program)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap();
            let pids = pids(&program);
            std::thread::sleep(Duration::from_millis(300));
            let held = pids.iter().all(|pid| runs(*pid));
            owner.kill().unwrap();
            owner.wait().unwrap();
            assert!(held, "the lock was gone while its owner was running");
            until("both processes end with their owner", || {
                pids.iter().all(|pid| !runs(*pid)).then_some(())
            });
        }

        #[test]
        fn a_host_without_the_program_or_without_logind_works() {
            assert!(spawn(OsStr::new("/nonexistent/systemd-inhibit"), "idle").is_err());
            // Whatever this host has, taking and giving back never fails.
            let state = super::super::AwakeState::new(Box::new(super::super::PlatformSleepGuard));
            for _ in 0..3 {
                state.enter().unwrap();
                state.leave();
            }
            assert_eq!(state.active(), 0);
        }
    }
}

/// Reference-counted assertion: the first active user acquires, the last one
/// releases.
pub struct AwakeState {
    guard: Box<dyn SleepGuard>,
    active: AtomicUsize,
    held: Mutex<Option<Box<dyn SleepAssertion>>>,
}

impl AwakeState {
    pub fn new(guard: Box<dyn SleepGuard>) -> Self {
        Self {
            guard,
            active: AtomicUsize::new(0),
            held: Mutex::new(None),
        }
    }

    /// Take one reference. The first reference acquires the platform
    /// assertion; when that fails nothing is counted, so a failed `enter`
    /// needs no matching `leave`.
    pub fn enter(&self) -> Result<(), String> {
        // The lock orders this against `leave`, so the count and the held
        // assertion always agree.
        let mut held = self.held.lock().unwrap_or_else(|p| p.into_inner());
        if self.active.load(Ordering::SeqCst) == 0 {
            *held = Some(self.guard.acquire()?);
        }
        self.active.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    /// Give one reference back; the last one releases the assertion.
    ///
    /// A `leave` with nothing held is a caller bug. It is refused rather
    /// than counted: the counter is unsigned, and letting it wrap would
    /// mean the assertion is never acquired again.
    pub fn leave(&self) {
        let mut held = self.held.lock().unwrap_or_else(|p| p.into_inner());
        let current = self.active.load(Ordering::SeqCst);
        debug_assert!(current > 0, "sleep guard released more often than taken");
        if current == 0 {
            return;
        }
        self.active.store(current - 1, Ordering::SeqCst);
        if current == 1 {
            *held = None;
        }
    }

    pub fn active(&self) -> usize {
        self.active.load(Ordering::SeqCst)
    }

    pub fn held(&self) -> MutexGuard<'_, Option<Box<dyn SleepAssertion>>> {
        self.held.lock().unwrap_or_else(|p| p.into_inner())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_assertion_is_tied_to_the_owning_process() {
        assert_eq!(caffeinate_args(4242), ["-i", "-w", "4242"]);
    }

    /// The property the `-w` argument buys: once the owner is gone, however
    /// it went, the assertion goes with it. A stand-in owner is killed here
    /// the way a crashed or force-quit runtime would be.
    #[cfg(target_os = "macos")]
    #[test]
    fn the_assertion_ends_when_its_owner_is_killed() {
        use std::time::{Duration, Instant};

        let mut owner = Command::new("sleep")
            .arg("60")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("start a stand-in owner");
        let mut assertion = match spawn_caffeinate(owner.id()) {
            Ok(child) => child,
            Err(error) => {
                let _ = owner.kill();
                let _ = owner.wait();
                panic!("cannot start caffeinate: {error}");
            }
        };

        // While the owner lives, the assertion stays.
        std::thread::sleep(Duration::from_millis(500));
        let early = assertion.try_wait().expect("poll caffeinate");

        owner.kill().expect("kill the stand-in owner");
        owner.wait().expect("reap the stand-in owner");

        let deadline = Instant::now() + Duration::from_secs(10);
        let mut ended = None;
        while Instant::now() < deadline {
            if let Some(status) = assertion.try_wait().expect("poll caffeinate") {
                ended = Some(status);
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        if ended.is_none() {
            let _ = assertion.kill();
            let _ = assertion.wait();
        }

        assert!(
            early.is_none(),
            "caffeinate ended while its owner was still running: {early:?}"
        );
        assert!(
            ended.is_some(),
            "caffeinate was still running 10 s after its owner was killed"
        );
    }
}
