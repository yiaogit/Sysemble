//! The SSH socket: a Unix socket file, and one thread that joins every
//! connection to it with a port on 127.0.0.1 behind which the guest's port 22
//! is.

use std::fs::File;
use std::io;
use std::net::{Ipv4Addr, SocketAddrV4, TcpStream};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::thread::JoinHandle;

use super::relay::{self, Flow};
use crate::sys;

#[derive(Debug)]
pub struct Bridge {
    path: PathBuf,
    /// Until `serve`: connections that come earlier wait in its queue.
    listener: Option<UnixListener>,
    running: Option<Running>,
}

#[derive(Debug)]
struct Running {
    thread: JoinHandle<()>,
    /// The thread ends when this is closed.
    _stop: OwnedFd,
}

impl Bridge {
    /// Take the socket file that belongs to `state_dir`. One left behind by a
    /// helper that was killed is replaced; one that still answers is not.
    pub fn bind(directory: &Path, state_dir: &Path) -> io::Result<Self> {
        let path = directory.join(format!("{}.sock", sys::digest(state_dir)));
        let _alone = lock(directory)?;
        match UnixStream::connect(&path) {
            Ok(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::AddrInUse,
                    format!("another helper is serving {}", state_dir.display()),
                ))
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) if error.kind() == io::ErrorKind::ConnectionRefused => {
                std::fs::remove_file(&path)?;
            }
            Err(error) => return Err(error),
        }
        let listener = UnixListener::bind(&path)?;
        let bridge = Self {
            path,
            listener: Some(listener),
            running: None,
        };
        // The directory is private as well, so nobody comes in before this.
        std::fs::set_permissions(&bridge.path, std::fs::Permissions::from_mode(0o600))?;
        Ok(bridge)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// From now on, connections reach `port` on 127.0.0.1.
    pub fn serve(&mut self, port: u16) -> io::Result<()> {
        let Some(listener) = self.listener.take() else {
            return Err(io::Error::other("the SSH socket is already being served"));
        };
        listener.set_nonblocking(true)?;
        let (stop, stopped) = sys::stream_pair()?;
        let thread = std::thread::Builder::new()
            .name("ssh-bridge".into())
            .spawn(move || {
                leave_signals_to_the_main_thread();
                run(&listener, port, &stopped);
            })?;
        self.running = Some(Running {
            thread,
            _stop: stop,
        });
        Ok(())
    }

    /// The thread has ended although nobody closed the bridge.
    pub fn failed(&self) -> bool {
        self.running
            .as_ref()
            .is_some_and(|running| running.thread.is_finished())
    }

    /// Cut every connection and remove the socket file.
    pub fn close(&mut self) {
        let was_open = self.listener.take().is_some() | self.running.is_some();
        if let Some(Running { thread, _stop }) = self.running.take() {
            drop(_stop);
            let _ = thread.join();
        }
        if was_open {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

impl Drop for Bridge {
    fn drop(&mut self) {
        self.close();
    }
}

/// Two helpers that find the same stale file must not both replace it.
fn lock(directory: &Path) -> io::Result<File> {
    let directory = File::open(directory)?;
    // SAFETY: a plain call on a descriptor that is open; closing it unlocks.
    if unsafe { libc::flock(directory.as_raw_fd(), libc::LOCK_EX) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(directory)
}

fn leave_signals_to_the_main_thread() {
    // SAFETY: an all-zero set is valid storage, and the calls only read or
    // write it.
    unsafe {
        let mut all: libc::sigset_t = std::mem::zeroed();
        libc::sigfillset(&mut all);
        libc::pthread_sigmask(libc::SIG_BLOCK, &all, std::ptr::null_mut());
    }
}

/// One connection from the socket, and the one to the guest that belongs to it.
struct Joined {
    /// In the order of their descriptors in `run`'s poll.
    flows: [Flow; 2],
    _client: UnixStream,
    _guest: TcpStream,
}

impl Joined {
    fn new(client: UnixStream, port: u16) -> io::Result<Self> {
        let guest = start_connecting(port)?;
        Ok(Self {
            flows: [
                Flow::new(client.as_raw_fd(), guest.as_raw_fd()),
                Flow::new(guest.as_raw_fd(), client.as_raw_fd()),
            ],
            _client: client,
            _guest: guest,
        })
    }
}

fn run(listener: &UnixListener, port: u16, stopped: &OwnedFd) {
    let mut joined: Vec<Joined> = Vec::new();
    let mut resting = false;
    loop {
        let listening = if resting { -1 } else { listener.as_raw_fd() };
        let mut entries = vec![
            relay::entry(stopped.as_raw_fd(), libc::POLLIN),
            relay::entry(listening, libc::POLLIN),
        ];
        for pair in &joined {
            entries.extend(pair.flows.iter().flat_map(Flow::interest));
        }
        if relay::poll(&mut entries, if resting { 100 } else { -1 }).is_err()
            || entries[0].revents != 0
        {
            return;
        }
        let flows = joined.iter_mut().flat_map(|pair| &mut pair.flows);
        for (flow, ready) in flows.zip(entries[2..].chunks(2)) {
            flow.advance(ready);
        }
        joined.retain(|pair| !pair.flows.iter().all(Flow::done));
        // Without descriptors the queue stays ready: rest instead of spinning.
        resting = entries[1].revents != 0 && accept_all(listener, port, &mut joined).is_err();
    }
}

fn accept_all(listener: &UnixListener, port: u16, joined: &mut Vec<Joined>) -> io::Result<()> {
    loop {
        match listener.accept() {
            // A guest that cannot be reached: the client sees its connection
            // closed, like one that `sshd` refuses.
            Ok((client, _)) => joined.extend(Joined::new(client, port).ok()),
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => return Ok(()),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
}

/// A connection that is ready once it can be written to. QEMU's network keeps
/// a queue of one, and a full queue would hold a blocking call, and with it
/// every other connection, for a second and more.
fn start_connecting(port: u16) -> io::Result<TcpStream> {
    let address = SocketAddrV4::new(Ipv4Addr::LOCALHOST, port);
    // SAFETY: the socket is owned as soon as it is known to be one, and the
    // address outlives the call that reads it.
    unsafe {
        let fd = libc::socket(
            libc::AF_INET,
            libc::SOCK_STREAM | libc::SOCK_NONBLOCK | libc::SOCK_CLOEXEC,
            0,
        );
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        let stream = TcpStream::from(OwnedFd::from_raw_fd(fd));
        let mut raw: libc::sockaddr_in = std::mem::zeroed();
        raw.sin_family = libc::AF_INET as libc::sa_family_t;
        raw.sin_port = address.port().to_be();
        raw.sin_addr.s_addr = u32::from(*address.ip()).to_be();
        let length = std::mem::size_of_val(&raw) as libc::socklen_t;
        if libc::connect(fd, (&raw const raw).cast(), length) != 0 {
            let error = io::Error::last_os_error();
            if error.raw_os_error() != Some(libc::EINPROGRESS) {
                return Err(error);
            }
        }
        // `ssh` cannot ask for this itself when it does not hold the socket.
        stream.set_nodelay(true)?;
        Ok(stream)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sys::tests::TempDir;
    use std::io::{Read, Write};
    use std::net::{Shutdown, TcpListener};
    use std::time::Duration;

    const STATE: &str = "/状态/one";

    fn bridge(directory: &TempDir) -> Bridge {
        Bridge::bind(&directory.0, Path::new(STATE)).expect("a socket file")
    }

    /// A pretend SSH server on 127.0.0.1; every connection gets a thread.
    fn server(serve: impl Fn(TcpStream) + Send + Sync + 'static) -> u16 {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("a listener");
        let port = listener.local_addr().expect("its address").port();
        let serve = std::sync::Arc::new(serve);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let serve = serve.clone();
                std::thread::spawn(move || serve(stream.expect("a connection")));
            }
        });
        port
    }

    fn client(bridge: &Bridge) -> UnixStream {
        let stream = UnixStream::connect(bridge.path()).expect("the socket file");
        // A test that waits for ever says nothing.
        stream
            .set_read_timeout(Some(Duration::from_secs(20)))
            .expect("a timeout");
        stream
    }

    /// `length` bytes that differ from one `seed` and one place to the next.
    fn bytes(length: usize, seed: u32) -> Vec<u8> {
        let mut state = seed | 1;
        std::iter::repeat_with(|| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            state as u8
        })
        .take(length)
        .collect()
    }

    fn all(mut stream: impl Read) -> Vec<u8> {
        let mut found = Vec::new();
        stream.read_to_end(&mut found).expect("the end");
        found
    }

    #[test]
    fn the_end_of_one_direction_leaves_the_other_open() {
        let directory = TempDir::new("bridge-half");
        let mut bridge = bridge(&directory);
        // Answers only after it has seen the end.
        let port = server(|mut stream| {
            let mut said = all(&stream);
            said.reverse();
            stream.write_all(&said).expect("room");
        });
        bridge.serve(port).expect("a thread");
        let mut stream = client(&bridge);
        let mut said = bytes(3 << 20, 7);
        stream.write_all(&said).expect("room");
        stream.shutdown(Shutdown::Write).expect("an end");
        said.reverse();
        assert!(all(&stream) == said);
    }

    #[test]
    fn large_transfers_run_both_ways_at_once() {
        let directory = TempDir::new("bridge-large");
        let mut bridge = bridge(&directory);
        const SIZE: usize = 12 << 20;
        let port = server(|stream| {
            let mut out = stream.try_clone().expect("a second handle");
            let sending = std::thread::spawn(move || {
                out.write_all(&bytes(SIZE, 1)).expect("room");
                out.shutdown(Shutdown::Write).expect("an end");
            });
            assert!(all(&stream) == bytes(SIZE, 2));
            sending.join().expect("all sent");
        });
        bridge.serve(port).expect("a thread");
        let stream = client(&bridge);
        let mut out = stream.try_clone().expect("a second handle");
        let sending = std::thread::spawn(move || {
            out.write_all(&bytes(SIZE, 2)).expect("room");
            out.shutdown(Shutdown::Write).expect("an end");
        });
        assert!(all(&stream) == bytes(SIZE, 1));
        sending.join().expect("all sent");
    }

    #[test]
    fn many_connections_are_open_side_by_side() {
        let directory = TempDir::new("bridge-many");
        let mut bridge = bridge(&directory);
        let port = server(|mut stream| {
            let mut buffer = [0; 4096];
            while let Ok(count @ 1..) = stream.read(&mut buffer) {
                stream.write_all(&buffer[..count]).expect("room");
            }
        });
        bridge.serve(port).expect("a thread");
        let mut clients: Vec<UnixStream> = (0..100).map(|_| client(&bridge)).collect();
        for round in 0..3_u8 {
            for (number, stream) in clients.iter_mut().enumerate() {
                stream.write_all(&[round, number as u8]).expect("room");
            }
            for (number, stream) in clients.iter_mut().enumerate() {
                let mut answer = [0; 2];
                stream.read_exact(&mut answer).expect("an answer");
                assert_eq!(answer, [round, number as u8]);
            }
        }
    }

    #[test]
    fn a_client_that_leaves_ends_its_connection_to_the_guest() {
        let directory = TempDir::new("bridge-leaves");
        let mut bridge = bridge(&directory);
        let (report, reported) = std::sync::mpsc::channel();
        let port = server(move |mut stream| {
            stream.write_all(b"banner").expect("room");
            let _ = report.send(all(&stream));
        });
        bridge.serve(port).expect("a thread");
        let mut stream = client(&bridge);
        let mut banner = [0; 6];
        stream.read_exact(&mut banner).expect("the banner");
        stream.write_all(b"last words").expect("room");
        drop(stream);
        let heard = reported.recv_timeout(Duration::from_secs(20));
        assert_eq!(heard.expect("the end"), b"last words");
    }

    #[test]
    fn a_guest_that_does_not_answer_looks_like_a_closed_connection() {
        let directory = TempDir::new("bridge-away");
        let mut bridge = bridge(&directory);
        let port = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .and_then(|listener| listener.local_addr())
            .expect("a port that is free again")
            .port();
        bridge.serve(port).expect("a thread");
        for _ in 0..3 {
            let mut stream = client(&bridge);
            assert!(!matches!(stream.read(&mut [0; 8]), Ok(1..)));
        }
        assert!(!bridge.failed());
    }

    #[test]
    fn a_connection_that_comes_early_waits_for_the_guest() {
        let directory = TempDir::new("bridge-early");
        let mut bridge = bridge(&directory);
        let stream = client(&bridge);
        let port = server(|mut stream| stream.write_all(b"banner").expect("room"));
        bridge.serve(port).expect("a thread");
        assert_eq!(all(&stream), b"banner");
    }

    #[test]
    fn closing_cuts_what_is_open_and_removes_the_file() {
        let directory = TempDir::new("bridge-close");
        let mut bridge = bridge(&directory);
        let port = server(|mut stream| {
            stream.write_all(b"x").expect("room");
            all(&stream);
        });
        bridge.serve(port).expect("a thread");
        assert!(bridge.serve(port).is_err());
        let mut stream = client(&bridge);
        stream.read_exact(&mut [0]).expect("a connection");
        bridge.close();
        assert_eq!(all(&stream), b"");
        assert!(!bridge.path().exists());
        assert!(!bridge.failed());
        // What another helper put there afterwards is not ours to remove.
        std::fs::write(bridge.path(), "").expect("a file");
        bridge.close();
        assert!(bridge.path().exists());
    }

    #[test]
    fn the_socket_file_is_for_this_user_only() {
        let directory = TempDir::new("bridge-mode");
        let bridge = bridge(&directory);
        let mode = std::fs::metadata(bridge.path()).expect("the file");
        assert_eq!(mode.permissions().mode() & 0o777, 0o600);
        let name = bridge.path().file_name().expect("a name");
        assert_eq!(
            name.to_str(),
            Some(&*format!("{}.sock", sys::digest(Path::new(STATE))))
        );
    }

    #[test]
    fn a_file_left_by_a_killed_helper_is_replaced() {
        let directory = TempDir::new("bridge-stale");
        let path = directory
            .0
            .join(format!("{}.sock", sys::digest(Path::new(STATE))));
        drop(UnixListener::bind(&path).expect("a socket file nobody serves"));
        assert!(path.exists());
        let mut bridge = bridge(&directory);
        let port = server(|mut stream| stream.write_all(b"new").expect("room"));
        bridge.serve(port).expect("a thread");
        assert_eq!(all(client(&bridge)), b"new");
    }

    #[test]
    fn a_socket_that_is_in_use_is_not_stolen() {
        let directory = TempDir::new("bridge-live");
        let mut first = bridge(&directory);
        for _ in 0..2 {
            // Once before the first one serves, once while it does.
            let error = Bridge::bind(&directory.0, Path::new(STATE)).expect_err("in use");
            assert_eq!(error.kind(), io::ErrorKind::AddrInUse);
            if first.running.is_none() {
                let port = server(|mut stream| stream.write_all(b"first").expect("room"));
                first.serve(port).expect("a thread");
            }
        }
        assert_eq!(all(client(&first)), b"first");
        Bridge::bind(&directory.0, Path::new("/another")).expect("another machine");
    }
}
