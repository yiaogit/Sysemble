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

/// macOS: `caffeinate -i -w <this process>`; other hosts: no-op (the Linux CI
/// has no sleepless requirement and the test suite uses a counting guard).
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
        #[cfg(not(target_os = "macos"))]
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
