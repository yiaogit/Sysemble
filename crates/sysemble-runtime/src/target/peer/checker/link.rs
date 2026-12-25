//! The link between the checker and the machine being judged (MP2b contract
//! item 8).
//!
//! Each of the two machines has a forwarder of its own ([`super::super::net`])
//! that only lets connections in, from a socket file on the host. The link
//! keeps a few connections open to the checker, saying nothing on them. When
//! the checker wants one it writes a byte; only then is a connection to the
//! machine being judged opened, and bytes are carried between the two. With
//! another first byte it asks about one port instead ([`super::link_look`]).
//! Neither machine can send the other a frame, and the machine being judged
//! cannot make any of this happen.

use std::collections::BTreeSet;
use std::io::{self, Read};
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use super::super::net::ports::PortProbe;
use super::link_look::{LookStats, Looks, LOGIN, LOOK};

/// Connections kept, so at most this many at once.
pub const CONNECTIONS: usize = 4;
/// Between two attempts to reach a checker that is not up yet.
const AGAIN: Duration = Duration::from_millis(100);

#[derive(Default)]
struct Shared {
    checker: PathBuf,
    /// The socket file of the machine being judged, in its present boot.
    target: Mutex<Option<PathBuf>>,
    stop: AtomicBool,
    /// What each carrier has open, to be shut from outside.
    open: Mutex<Vec<Vec<Arc<UnixStream>>>>,
    used: AtomicU64,
    to_target: AtomicU64,
    to_checker: AtomicU64,
    looks: Looks,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize)]
pub struct LinkStats {
    /// Connections the checker used.
    pub connections: u64,
    pub bytes_to_target: u64,
    pub bytes_to_checker: u64,
}

pub struct Link {
    shared: Arc<Shared>,
    carriers: Vec<JoinHandle<()>>,
}

impl Link {
    pub fn start(checker: PathBuf) -> io::Result<Link> {
        Link::start_naming(checker, BTreeSet::new())
    }

    /// The same, and the checker may ask about the ports `named`.
    pub fn start_naming(checker: PathBuf, named: BTreeSet<u16>) -> io::Result<Link> {
        let shared = Arc::new(Shared {
            checker,
            looks: Looks::at(named),
            open: Mutex::new((0..CONNECTIONS).map(|_| Vec::new()).collect()),
            ..Shared::default()
        });
        let mut link = Link {
            shared: Arc::clone(&shared),
            carriers: Vec::new(),
        };
        for index in 0..CONNECTIONS {
            let shared = Arc::clone(&shared);
            // When one cannot be made, dropping `link` ends the others.
            link.carriers.push(
                std::thread::Builder::new()
                    .name("checker-link".to_string())
                    .spawn(move || {
                        while !shared.stop.load(Ordering::SeqCst) {
                            let carried = shared.carry_one(index);
                            shared.forget(index);
                            if !carried.unwrap_or(false) {
                                std::thread::sleep(AGAIN);
                            }
                        }
                    })?,
            );
        }
        Ok(link)
    }

    /// Where the machine being judged is reached from now on.
    pub fn set_target(&self, socket: PathBuf) {
        *lock(&self.shared.target) = Some(socket);
    }

    /// How ports of the machine being judged are looked at from now on.
    pub fn set_ports(&self, ports: Option<Arc<dyn PortProbe>>) {
        self.shared.looks.set_ports(ports);
    }

    pub fn look_stats(&self) -> LookStats {
        self.shared.looks.stats()
    }

    pub fn stats(&self) -> LinkStats {
        LinkStats {
            connections: self.shared.used.load(Ordering::Relaxed),
            bytes_to_target: self.shared.to_target.load(Ordering::Relaxed),
            bytes_to_checker: self.shared.to_checker.load(Ordering::Relaxed),
        }
    }
}

impl Link {
    /// End every connection; what was carried in all, and what was asked.
    pub fn stats_at_the_end(mut self) -> (LinkStats, LookStats) {
        self.end();
        (self.stats(), self.look_stats())
    }

    fn end(&mut self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        for stream in lock(&self.shared.open).iter().flatten() {
            let _ = stream.shutdown(Shutdown::Both);
        }
        for carrier in self.carriers.drain(..) {
            let _ = carrier.join();
        }
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        self.end();
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl Shared {
    /// Remember an open connection so that stopping can end it; one opened
    /// just as the link stops is ended here.
    fn remember(&self, index: usize, stream: UnixStream) -> io::Result<Arc<UnixStream>> {
        // Shared, not duplicated: a connection that waits takes one
        // descriptor here.
        let stream = Arc::new(stream);
        lock(&self.open)[index].push(Arc::clone(&stream));
        if self.stop.load(Ordering::SeqCst) {
            stream.shutdown(Shutdown::Both)?;
        }
        Ok(stream)
    }

    fn forget(&self, index: usize) {
        lock(&self.open)[index].clear();
    }

    /// One connection of the checker's, from opening it to its end. Whether
    /// it was used.
    fn carry_one(&self, index: usize) -> io::Result<bool> {
        let checker = self.remember(index, UnixStream::connect(&self.checker)?)?;
        let mut wanted = [0u8; 1];
        if (&*checker).read(&mut wanted)? == 0 {
            return Ok(false);
        }
        self.used.fetch_add(1, Ordering::Relaxed);
        match wanted[0] {
            LOGIN => {}
            LOOK => {
                let going = || !self.stop.load(Ordering::SeqCst);
                self.looks.answer(&checker, &going)?;
                return Ok(true);
            }
            _ => {
                let _ = checker.shutdown(Shutdown::Both);
                return Ok(true);
            }
        }
        let socket = lock(&self.target).clone();
        // Not there, or not up: the checker's SSH client sees its connection
        // end, as it would in a workspace.
        let Some(target) = socket.and_then(|socket| UnixStream::connect(socket).ok()) else {
            let _ = checker.shutdown(Shutdown::Both);
            return Ok(true);
        };
        let target = self.remember(index, target)?;
        std::thread::scope(|scope| {
            // A thread that cannot be started ends the connection, not the
            // link.
            let other = std::thread::Builder::new()
                .spawn_scoped(scope, || copy(&checker, &target, &self.to_target));
            if other.is_err() {
                let _ = checker.shutdown(Shutdown::Both);
                let _ = target.shutdown(Shutdown::Both);
                return;
            }
            copy(&target, &checker, &self.to_checker);
        });
        Ok(true)
    }
}

/// Carry `from` to `to` until it ends, then say so there. When `to` takes no
/// more, both are done.
fn copy(mut from: &UnixStream, mut to: &UnixStream, count: &AtomicU64) {
    let mut buffer = vec![0u8; 64 * 1024];
    loop {
        match from.read(&mut buffer) {
            Ok(0) => {
                let _ = to.shutdown(Shutdown::Write);
                return;
            }
            Ok(n) => {
                if io::Write::write_all(&mut to, &buffer[..n]).is_err() {
                    break;
                }
                count.fetch_add(n as u64, Ordering::Relaxed);
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => break,
        }
    }
    let _ = from.shutdown(Shutdown::Both);
    let _ = to.shutdown(Shutdown::Both);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::os::unix::net::UnixListener;

    #[test]
    fn nothing_reaches_the_target_until_the_checker_asks_and_stopping_ends_it() {
        let dir = std::env::temp_dir().join(format!("sysemble-link-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let checker = UnixListener::bind(dir.join("c.sock")).unwrap();
        let target = UnixListener::bind(dir.join("t.sock")).unwrap();
        target.set_nonblocking(true).unwrap();
        let link = Link::start(dir.join("c.sock")).unwrap();

        // No machine to judge yet: a connection that is wanted just ends.
        let (mut early, _) = checker.accept().unwrap();
        early.write_all(&[1]).unwrap();
        assert_eq!(early.read(&mut [0u8; 8]).unwrap(), 0);

        link.set_target(dir.join("t.sock"));
        let mut waiting: Vec<UnixStream> = (0..CONNECTIONS)
            .map(|_| checker.accept().unwrap().0)
            .collect();
        std::thread::sleep(Duration::from_millis(50));
        assert!(target.accept().is_err(), "reached before it was asked for");

        let mut used = waiting.remove(0);
        used.write_all(&[1]).unwrap();
        used.write_all(b"client").unwrap();
        target.set_nonblocking(false).unwrap();
        let (mut server, _) = target.accept().unwrap();
        let mut said = [0u8; 6];
        server.read_exact(&mut said).unwrap();
        assert_eq!(&said, b"client", "the asking byte is not carried");
        server.write_all(b"server").unwrap();
        drop(server);
        let mut answer = Vec::new();
        used.read_to_end(&mut answer).unwrap();
        assert_eq!(answer, b"server");
        drop(used);
        // Another takes its place.
        let _next = checker.accept().unwrap();
        assert_eq!(
            link.stats(),
            LinkStats {
                connections: 2,
                bytes_to_target: 6,
                bytes_to_checker: 6
            }
        );

        drop(link);
        for mut one in waiting {
            assert_eq!(one.read(&mut [0u8; 1]).unwrap(), 0);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
