//! One port forward's sockets (design 0029 §6): a listener on the host's
//! loopback, and for each connection accepted one connection into the
//! machine with bytes copied both ways. What is carried is never looked at
//! and never logged.
//!
//! The address is not a parameter anywhere in this file: a forward listens
//! on 127.0.0.1 and nowhere else.

use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, Shutdown, SocketAddr, SocketAddrV4, TcpListener, TcpStream};
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// How long the loop waits for a connection before it looks at whether it
/// is to stop, and whether the machine is still there.
const TURN_MS: i32 = 100;
/// How long somebody on the port may take to answer before the port counts
/// as free (on the loopback an answer comes at once).
const TAKEN_PROBE: Duration = Duration::from_millis(250);
/// For how long a closed port may still answer, and how often it is asked.
/// Another thread that starts a program at that moment hands it a copy of
/// every descriptor, and until the program itself runs, some milliseconds
/// later, the listener is there: measured on both hosts, up to 6 ms.
const LETTING_GO: Duration = Duration::from_millis(250);
const LETTING_GO_TURN: Duration = Duration::from_millis(1);
/// At most this many connections through one forward at once; more wait in
/// the listener's queue.
pub const CONNECTIONS_MAX: usize = 32;

/// A connection into the machine.
pub enum GuestStream {
    /// To a workspace's own address.
    Tcp(TcpStream),
    /// Through a peer target's forwarding loop.
    Unix(UnixStream),
}

impl GuestStream {
    fn try_clone(&self) -> io::Result<Self> {
        Ok(match self {
            GuestStream::Tcp(stream) => GuestStream::Tcp(stream.try_clone()?),
            GuestStream::Unix(stream) => GuestStream::Unix(stream.try_clone()?),
        })
    }

    fn shutdown(&self, how: Shutdown) {
        let _ = match self {
            GuestStream::Tcp(stream) => stream.shutdown(how),
            GuestStream::Unix(stream) => stream.shutdown(how),
        };
    }
}

impl Read for GuestStream {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        match self {
            GuestStream::Tcp(stream) => stream.read(buffer),
            GuestStream::Unix(stream) => stream.read(buffer),
        }
    }
}

impl Write for GuestStream {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        match self {
            GuestStream::Tcp(stream) => stream.write(buffer),
            GuestStream::Unix(stream) => stream.write(buffer),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// How a forward gets into its machine.
pub trait Way: Send + Sync {
    /// A new connection to the machine's port.
    fn connect(&self) -> io::Result<GuestStream>;
    /// Whether the machine this way leads into is still the one it was
    /// opened for. Asked several times a second; must not block.
    fn standing(&self) -> bool;
    /// Whether another connection can be carried while this forward has
    /// `open` of them. While there is no room, more wait to be accepted.
    fn room(&self, open: usize) -> bool {
        open < CONNECTIONS_MAX
    }
}

/// Why a forward could not be opened.
#[derive(Debug)]
pub enum OpenError {
    Taken,
    Failed(io::Error),
}

/// The listener of a forward: 127.0.0.1, `port` or one the system assigns.
///
/// Whoever answers on the port already is asked for first: where another
/// program listens on every address, binding the loopback alone can succeed
/// and would take that program's connections away.
pub fn listen(port: u16) -> Result<(TcpListener, u16), OpenError> {
    let address = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, port));
    if port != 0 && TcpStream::connect_timeout(&address, TAKEN_PROBE).is_ok() {
        return Err(OpenError::Taken);
    }
    let listener = TcpListener::bind(address).map_err(|error| {
        if error.kind() == io::ErrorKind::AddrInUse {
            OpenError::Taken
        } else {
            OpenError::Failed(error)
        }
    })?;
    listener.set_nonblocking(true).map_err(OpenError::Failed)?;
    let bound = listener.local_addr().map_err(OpenError::Failed)?;
    if !bound.ip().is_loopback() {
        return Err(OpenError::Failed(io::Error::other(
            "the listener is not on the loopback",
        )));
    }
    Ok((listener, bound.port()))
}

/// Close the listener, and come back once nobody answers on its port.
fn let_go(listener: TcpListener) {
    let address = listener.local_addr();
    drop(listener);
    let Ok(address) = address else { return };
    let deadline = Instant::now() + LETTING_GO;
    while TcpStream::connect_timeout(&address, TAKEN_PROBE).is_ok() && Instant::now() < deadline {
        std::thread::sleep(LETTING_GO_TURN);
    }
}

/// Both sides of one connection, kept so that closing the forward ends it.
struct Pair {
    client: TcpStream,
    guest: Option<GuestStream>,
}

impl Pair {
    fn cut(&self) {
        let _ = self.client.shutdown(Shutdown::Both);
        if let Some(guest) = &self.guest {
            guest.shutdown(Shutdown::Both);
        }
    }
}

#[derive(Default)]
struct Open {
    next: u64,
    pairs: Vec<(u64, Pair)>,
}

struct Shared {
    stop: AtomicBool,
    open: Mutex<Open>,
}

impl Shared {
    fn open(&self) -> std::sync::MutexGuard<'_, Open> {
        self.open.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn stopping(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }

    fn cut_all(&self) {
        for (_, pair) in &self.open().pairs {
            pair.cut();
        }
    }
}

/// A forward that is open. Dropping it closes the listener and every
/// connection, and waits for the loop to have let go of the port.
pub struct Relay {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl Relay {
    /// Accept on `listener` and carry each connection along `way`. `ended`
    /// is called, once, when the loop ends by itself because the way no
    /// longer stands; not when the relay is dropped.
    pub fn start(
        listener: TcpListener,
        way: Arc<dyn Way>,
        ended: impl FnOnce() + Send + 'static,
    ) -> io::Result<Self> {
        let shared = Arc::new(Shared {
            stop: AtomicBool::new(false),
            open: Mutex::new(Open::default()),
        });
        let thread = std::thread::Builder::new()
            .name("sysemble-forward".to_string())
            .spawn({
                let shared = Arc::clone(&shared);
                move || {
                    let gone = accept(&listener, &way, &shared);
                    // The port is free before anybody is told.
                    let_go(listener);
                    shared.cut_all();
                    if gone {
                        ended();
                    }
                }
            })?;
        Ok(Self {
            shared,
            thread: Some(thread),
        })
    }

    /// How many connections are open now.
    pub fn connections(&self) -> usize {
        self.shared.open().pairs.len()
    }
}

impl Drop for Relay {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        self.shared.cut_all();
        if let Some(thread) = self.thread.take() {
            // The loop itself may drop the last hold on the relay, from
            // `ended`.
            if thread.thread().id() != std::thread::current().id() {
                let _ = thread.join();
            }
        }
        // A connection taken between the first cut and the end of the loop.
        self.shared.cut_all();
    }
}

/// The loop. `true` when it ended because the way no longer stands.
fn accept(listener: &TcpListener, way: &Arc<dyn Way>, shared: &Arc<Shared>) -> bool {
    while !shared.stopping() {
        if !way.standing() {
            return true;
        }
        let open = shared.open().pairs.len();
        if !way.room(open) {
            std::thread::sleep(Duration::from_millis(TURN_MS as u64 / 5));
            continue;
        }
        let mut ready = libc::pollfd {
            fd: listener.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: one valid pollfd whose descriptor stays open for the call.
        let count = unsafe { libc::poll(&mut ready, 1, TURN_MS) };
        if count <= 0 {
            continue;
        }
        match listener.accept() {
            Ok((client, _)) => take(client, way, shared),
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
            // Out of descriptors, or a connection that has gone already:
            // not at full speed.
            Err(_) => std::thread::sleep(Duration::from_millis(20)),
        }
    }
    false
}

/// Carry one connection on threads of its own.
fn take(client: TcpStream, way: &Arc<dyn Way>, shared: &Arc<Shared>) {
    // On macOS an accepted socket inherits the listener's flag.
    if client.set_nonblocking(false).is_err() {
        return;
    }
    let _ = client.set_nodelay(true);
    let Ok(kept) = client.try_clone() else { return };
    let id = {
        let mut open = shared.open();
        let id = open.next;
        open.next += 1;
        open.pairs.push((
            id,
            Pair {
                client: kept,
                guest: None,
            },
        ));
        id
    };
    let way = Arc::clone(way);
    let carried = Arc::clone(shared);
    let started = std::thread::Builder::new()
        .name("sysemble-forward-conn".to_string())
        .spawn(move || {
            carry(client, &way, &carried, id);
            carried.open().pairs.retain(|(other, _)| *other != id);
        });
    if started.is_err() {
        shared.open().pairs.retain(|(other, _)| *other != id);
    }
}

fn carry(client: TcpStream, way: &Arc<dyn Way>, shared: &Arc<Shared>, id: u64) {
    let Ok(guest) = way.connect() else {
        let _ = client.shutdown(Shutdown::Both);
        return;
    };
    let (Ok(kept), Ok(guest_read), Ok(client_read)) =
        (guest.try_clone(), guest.try_clone(), client.try_clone())
    else {
        guest.shutdown(Shutdown::Both);
        let _ = client.shutdown(Shutdown::Both);
        return;
    };
    {
        let mut open = shared.open();
        if let Some((_, pair)) = open.pairs.iter_mut().find(|(other, _)| *other == id) {
            pair.guest = Some(kept);
            // The forward was closed while this connected.
            if shared.stopping() {
                pair.cut();
            }
        }
    }
    let up = std::thread::Builder::new()
        .name("sysemble-forward-up".to_string())
        .spawn(move || {
            let (mut from, mut to) = (client_read, guest);
            let whole = copy(&mut from, &mut to);
            to.shutdown(if whole {
                Shutdown::Write
            } else {
                Shutdown::Both
            });
            if !whole {
                let _ = from.shutdown(Shutdown::Both);
            }
        });
    let (mut from, mut to) = (guest_read, client);
    let whole = up.is_ok() && copy(&mut from, &mut to);
    if whole {
        let _ = to.shutdown(Shutdown::Write);
    } else {
        from.shutdown(Shutdown::Both);
        let _ = to.shutdown(Shutdown::Both);
    }
    if let Ok(up) = up {
        let _ = up.join();
    }
}

/// Copy until `from` ends; `false` when either side failed.
fn copy(from: &mut impl Read, to: &mut impl Write) -> bool {
    let mut buffer = vec![0u8; 64 << 10];
    loop {
        match from.read(&mut buffer) {
            Ok(0) => return true,
            Ok(n) => {
                if to.write_all(&buffer[..n]).is_err() {
                    return false;
                }
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => return false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    /// The guest: a server on the loopback that sends back what it gets,
    /// after the other side has ended for `late`.
    struct Echo {
        port: u16,
        standing: AtomicBool,
        max: usize,
    }

    impl Echo {
        fn new(max: usize) -> Arc<Self> {
            let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
            let port = listener.local_addr().unwrap().port();
            std::thread::spawn(move || {
                for stream in listener.incoming().flatten() {
                    std::thread::spawn(move || {
                        let (mut from, mut to) = (stream.try_clone().unwrap(), stream);
                        copy(&mut from, &mut to);
                        let _ = to.shutdown(Shutdown::Write);
                    });
                }
            });
            Arc::new(Self {
                port,
                standing: AtomicBool::new(true),
                max,
            })
        }
    }

    impl Way for Echo {
        fn connect(&self) -> io::Result<GuestStream> {
            TcpStream::connect((Ipv4Addr::LOCALHOST, self.port)).map(GuestStream::Tcp)
        }
        fn standing(&self) -> bool {
            self.standing.load(Ordering::SeqCst)
        }
        fn room(&self, open: usize) -> bool {
            open < self.max
        }
    }

    fn dial(port: u16) -> TcpStream {
        let stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        stream
    }

    fn says(stream: &mut TcpStream, text: &[u8]) -> Vec<u8> {
        stream.write_all(text).unwrap();
        let mut back = vec![0u8; text.len()];
        stream.read_exact(&mut back).unwrap();
        back
    }

    fn until(mut check: impl FnMut() -> bool) -> bool {
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            if check() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        false
    }

    #[test]
    fn a_forward_listens_on_the_loopback_and_nowhere_else() {
        for wanted in [0, {
            let (listener, port) = listen(0).unwrap();
            drop(listener);
            port
        }] {
            let (listener, port) = listen(wanted).unwrap();
            assert_ne!(port, 0);
            assert_eq!(
                listener.local_addr().unwrap(),
                SocketAddr::from(([127, 0, 0, 1], port))
            );
            // Another address of the same host does not reach it.
            let elsewhere = SocketAddr::from(([127, 0, 0, 2], port));
            assert!(TcpStream::connect_timeout(&elsewhere, Duration::from_millis(300)).is_err());
        }
    }

    #[test]
    fn a_port_somebody_answers_on_is_taken_whatever_address_they_bound() {
        let loopback = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = loopback.local_addr().unwrap().port();
        assert!(matches!(listen(port), Err(OpenError::Taken)));
        drop(loopback);
        assert!(until(|| listen(port).is_ok()));
    }

    #[test]
    fn bytes_go_both_ways_and_an_end_is_passed_on() {
        let guest = Echo::new(8);
        let (listener, port) = listen(0).unwrap();
        let relay = Relay::start(listener, guest, || {}).unwrap();
        let mut one = dial(port);
        let mut two = dial(port);
        assert_eq!(says(&mut one, b"first"), b"first");
        assert_eq!(says(&mut two, b"second"), b"second");
        // Half a connection: the client has said everything, and still gets
        // the whole answer.
        let big: Vec<u8> = (0..3_000_000u32).map(|n| (n % 251) as u8).collect();
        let sent = big.clone();
        let mut writer = one.try_clone().unwrap();
        let sending = std::thread::spawn(move || {
            writer.write_all(&sent).unwrap();
            writer.shutdown(Shutdown::Write).unwrap();
        });
        let mut back = Vec::new();
        one.read_to_end(&mut back).unwrap();
        sending.join().unwrap();
        assert!(back == big, "{} bytes back", back.len());
        assert!(until(|| relay.connections() == 1));
    }

    #[test]
    fn dropping_it_closes_the_port_and_the_connections() {
        let guest = Echo::new(8);
        let (listener, port) = listen(0).unwrap();
        let ended = Arc::new(AtomicUsize::new(0));
        let relay = Relay::start(listener, guest, {
            let ended = Arc::clone(&ended);
            move || {
                ended.fetch_add(1, Ordering::SeqCst);
            }
        })
        .unwrap();
        let mut open = dial(port);
        assert_eq!(says(&mut open, b"x"), b"x");
        drop(relay);
        assert!(TcpStream::connect((Ipv4Addr::LOCALHOST, port)).is_err());
        let mut rest = Vec::new();
        let _ = open.read_to_end(&mut rest);
        assert!(rest.is_empty());
        assert_eq!(ended.load(Ordering::SeqCst), 0, "closed, not ended");
        assert!(listen(port).is_ok(), "the port is free again");
    }

    /// Another thread starting a program holds a copy of the listener for a
    /// moment: here one is held on purpose, for much longer.
    #[test]
    fn it_is_closed_only_when_nobody_answers_on_the_port() {
        let (listener, port) = listen(0).unwrap();
        let copy = listener.try_clone().unwrap();
        let relay = Relay::start(listener, Echo::new(8), || {}).unwrap();
        let holding = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(60));
            drop(copy);
        });
        drop(relay);
        assert!(TcpStream::connect((Ipv4Addr::LOCALHOST, port)).is_err());
        holding.join().unwrap();
    }

    #[test]
    fn it_ends_by_itself_when_the_machine_has_gone() {
        let guest = Echo::new(8);
        let (listener, port) = listen(0).unwrap();
        let ended = Arc::new(AtomicUsize::new(0));
        let relay = Relay::start(listener, Arc::clone(&guest) as Arc<dyn Way>, {
            let ended = Arc::clone(&ended);
            move || {
                ended.fetch_add(1, Ordering::SeqCst);
            }
        })
        .unwrap();
        let mut open = dial(port);
        assert_eq!(says(&mut open, b"x"), b"x");
        guest.standing.store(false, Ordering::SeqCst);
        assert!(until(|| ended.load(Ordering::SeqCst) == 1));
        assert!(TcpStream::connect((Ipv4Addr::LOCALHOST, port)).is_err());
        assert!(until(|| relay.connections() == 0));
    }

    #[test]
    fn a_guest_that_refuses_ends_only_that_connection() {
        struct Shut(AtomicUsize);
        impl Way for Shut {
            fn connect(&self) -> io::Result<GuestStream> {
                self.0.fetch_add(1, Ordering::SeqCst);
                Err(io::ErrorKind::ConnectionRefused.into())
            }
            fn standing(&self) -> bool {
                true
            }
        }
        let way = Arc::new(Shut(AtomicUsize::new(0)));
        let (listener, port) = listen(0).unwrap();
        let relay = Relay::start(listener, Arc::clone(&way) as Arc<dyn Way>, || {}).unwrap();
        for _ in 0..2 {
            let mut rest = Vec::new();
            let _ = dial(port).read_to_end(&mut rest);
            assert!(rest.is_empty());
        }
        assert_eq!(way.0.load(Ordering::SeqCst), 2);
        assert!(until(|| relay.connections() == 0));
    }

    #[test]
    fn more_connections_than_the_way_takes_wait_their_turn() {
        let guest = Echo::new(1);
        let (listener, port) = listen(0).unwrap();
        let _relay = Relay::start(listener, guest, || {}).unwrap();
        let mut first = dial(port);
        assert_eq!(says(&mut first, b"1"), b"1");
        let mut second = dial(port);
        second.write_all(b"2").unwrap();
        second
            .set_read_timeout(Some(Duration::from_millis(300)))
            .unwrap();
        let mut back = [0u8; 1];
        assert!(second.read_exact(&mut back).is_err(), "not yet");
        drop(first);
        second
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        second.read_exact(&mut back).unwrap();
        assert_eq!(&back, b"2");
    }
}
