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

/// macOS: `caffeinate -i`; other hosts: no-op (the Linux CI has no sleepless
/// requirement and the test suite uses a counting guard).
pub struct PlatformSleepGuard;

impl SleepGuard for PlatformSleepGuard {
    fn acquire(&self) -> Result<Box<dyn SleepAssertion>, String> {
        #[cfg(target_os = "macos")]
        {
            let child = Command::new("caffeinate")
                .arg("-i")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|error| format!("cannot start caffeinate: {error}"))?;
            Ok(Box::new(Caffeinate(child)))
        }
        #[cfg(not(target_os = "macos"))]
        {
            Ok(Box::new(NoopAssertion))
        }
    }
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

    pub fn enter(&self) -> Result<(), String> {
        let previous = self.active.fetch_add(1, Ordering::SeqCst);
        if previous == 0 {
            let assertion = self.guard.acquire()?;
            *self.held.lock().unwrap_or_else(|p| p.into_inner()) = Some(assertion);
        }
        Ok(())
    }

    pub fn leave(&self) {
        let previous = self.active.fetch_sub(1, Ordering::SeqCst);
        if previous == 1 {
            let mut held = self.held.lock().unwrap_or_else(|p| p.into_inner());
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
