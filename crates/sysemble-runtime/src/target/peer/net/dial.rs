//! Connections into a peer target asked for by the runtime itself, to a
//! port of the caller's (design 0029 §6): the same forwarding loop that
//! carries SSH, without the socket file. A port forward uses it.

use std::io;
use std::io::Write;
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::sync::{Arc, Mutex, PoisonError};

/// Of the loop's connections, this many may be asked for this way; the rest
/// stay for commands and files over SSH.
pub const DIALED_MAX: usize = 10;

#[derive(Default)]
struct Waiting {
    /// Connections asked for and not yet taken by the loop.
    asked: Vec<(UnixStream, u16)>,
    /// Connections the loop took and still carries.
    carried: usize,
    /// The loop has ended.
    ended: bool,
}

struct Shared {
    waiting: Mutex<Waiting>,
    /// Written to wake the loop.
    bell: UnixStream,
}

/// The asking end. It outlives the loop: then every call fails.
#[derive(Clone)]
pub struct Dialer {
    shared: Arc<Shared>,
}

/// The loop's end.
pub struct Dialed {
    shared: Arc<Shared>,
    bell: UnixStream,
}

/// The two ends.
pub fn dialer() -> io::Result<(Dialer, Dialed)> {
    let (ours, theirs) = UnixStream::pair()?;
    ours.set_nonblocking(true)?;
    theirs.set_nonblocking(true)?;
    let shared = Arc::new(Shared {
        waiting: Mutex::new(Waiting::default()),
        bell: ours,
    });
    Ok((
        Dialer {
            shared: Arc::clone(&shared),
        },
        Dialed {
            shared,
            bell: theirs,
        },
    ))
}

impl Dialer {
    /// A connection to the guest's `port`. It is open on this side at once;
    /// one the guest does not take ends without a byte.
    pub fn dial(&self, port: u16) -> io::Result<UnixStream> {
        let (ours, theirs) = UnixStream::pair()?;
        {
            let mut waiting = self.waiting();
            if waiting.ended {
                return Err(io::ErrorKind::NotConnected.into());
            }
            waiting.asked.push((theirs, port));
        }
        // A bell that is full rings already.
        let _ = (&self.shared.bell).write(&[1]);
        Ok(ours)
    }

    /// Whether the loop still runs: the machine has not been stopped.
    pub fn standing(&self) -> bool {
        !self.waiting().ended
    }

    /// How many connections asked for this way have not ended.
    pub fn open(&self) -> usize {
        let waiting = self.waiting();
        waiting.asked.len() + waiting.carried
    }

    fn waiting(&self) -> std::sync::MutexGuard<'_, Waiting> {
        self.shared
            .waiting
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }
}

impl Dialed {
    /// The descriptor that becomes readable when there is something to take.
    pub fn bell(&self) -> i32 {
        self.bell.as_raw_fd()
    }

    /// What has been asked for since the last time.
    pub fn take(&self) -> Vec<(UnixStream, u16)> {
        use std::io::Read;
        let mut rung = [0u8; 64];
        while matches!((&self.bell).read(&mut rung), Ok(n) if n > 0) {}
        let mut waiting = self.waiting();
        let taken = std::mem::take(&mut waiting.asked);
        waiting.carried += taken.len();
        taken
    }

    /// How many of those taken the loop still carries.
    pub fn carrying(&self, count: usize) {
        self.waiting().carried = count;
    }

    fn waiting(&self) -> std::sync::MutexGuard<'_, Waiting> {
        self.shared
            .waiting
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }
}

impl Drop for Dialed {
    fn drop(&mut self) {
        let mut waiting = self.waiting();
        waiting.ended = true;
        waiting.asked.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    #[test]
    fn what_is_asked_for_is_taken_once_and_the_end_is_known() {
        let (dialer, dialed) = dialer().unwrap();
        assert!(dialer.standing());
        let _one = dialer.dial(80).unwrap();
        let mut two = dialer.dial(443).unwrap();
        let ports: Vec<u16> = dialed.take().into_iter().map(|(_, port)| port).collect();
        assert_eq!(ports, [80, 443]);
        assert!(dialed.take().is_empty());
        assert_eq!(dialer.open(), 2);
        dialed.carrying(0);
        assert_eq!(dialer.open(), 0);
        // Taken and dropped: the asking side sees an end.
        assert_eq!(two.read(&mut [0u8; 1]).unwrap(), 0);
        let mut left = dialer.dial(80).unwrap();
        drop(dialed);
        assert!(!dialer.standing());
        assert_eq!(left.read(&mut [0u8; 1]).unwrap(), 0);
        assert!(dialer.dial(80).is_err());
    }
}
