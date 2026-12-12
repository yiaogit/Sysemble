//! The fast path to a target's screen (design 0023 §3): a socket file on
//! the host that takes one connection, checks a one-time token, and then
//! carries bytes to and from the emulator's remote display in the
//! workspace.
//!
//! The token is the whole guard: the agent usually runs as the same user of
//! this computer as the app, so the file's permissions do not keep it out.

use std::io::{Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::exec::{ExecError, SocketStream};

/// How long the first connection may take to come.
pub const TOKEN_WAIT: Duration = Duration::from_secs(sysemble_api::DISPLAY_TOKEN_SECONDS as u64);

/// How long a connection has to say the token once it is there.
const TOKEN_READ: Duration = Duration::from_secs(2);

/// The longest first line that is read: the token is 64 characters.
const TOKEN_LINE_MAX: usize = 80;

/// One opening of a target's display. Closing it ends everything it holds:
/// the socket file, the connection, the way into the workspace.
pub struct DisplayHandle {
    stop: AtomicBool,
    socket: PathBuf,
    client: Mutex<Option<UnixStream>>,
    inside: Mutex<Option<Box<dyn Fn() + Send + Sync>>>,
    finished: AtomicBool,
}

impl DisplayHandle {
    /// End it, from any thread, at any point. Closing twice is closing once.
    pub fn close(&self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = std::fs::remove_file(&self.socket);
        if let Some(client) = self
            .client
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take()
        {
            let _ = client.shutdown(std::net::Shutdown::Both);
        }
        if let Some(close) = self
            .inside
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take()
        {
            close();
        }
    }

    fn stopped(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }

    /// Whether its thread has ended: nothing is listening or carried.
    pub fn finished(&self) -> bool {
        self.finished.load(Ordering::SeqCst)
    }
}

/// What the caller is told.
pub struct Opened {
    pub handle: Arc<DisplayHandle>,
    pub socket: PathBuf,
    pub token: String,
}

/// 32 bytes of the operating system's randomness as 64 hexadecimal digits.
/// No fallback: a token that could be guessed is worse than none.
fn new_token() -> std::io::Result<String> {
    let mut bytes = [0u8; 32];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

/// Whether two byte strings are the same, in time that depends only on
/// their lengths.
fn same(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    left.iter()
        .zip(right)
        .fold(0u8, |difference, (a, b)| difference | (a ^ b))
        == 0
}

/// The first line of a connection, without its line end; `None` when it
/// does not come in time, is too long, or the connection ends first.
fn first_line(stream: &mut UnixStream) -> Option<Vec<u8>> {
    let deadline = Instant::now() + TOKEN_READ;
    let mut line = Vec::with_capacity(TOKEN_LINE_MAX);
    let mut byte = [0u8; 1];
    loop {
        let left = deadline.checked_duration_since(Instant::now())?;
        stream
            .set_read_timeout(Some(left.max(Duration::from_millis(1))))
            .ok()?;
        match stream.read(&mut byte) {
            Ok(1) if byte[0] == b'\n' => return Some(line),
            Ok(1) if line.len() < TOKEN_LINE_MAX => line.push(byte[0]),
            _ => return None,
        }
    }
}

/// Copy until either end is done.
fn carry(mut from: impl Read, mut to: impl Write) {
    let mut buffer = vec![0u8; 64 * 1024];
    loop {
        match from.read(&mut buffer) {
            Ok(0) | Err(_) => return,
            Ok(count) => {
                if to.write_all(&buffer[..count]).is_err() || to.flush().is_err() {
                    return;
                }
            }
        }
    }
}

/// Listen at a new socket file — `stem` and 16 characters of its own and
/// `.sock` — and return at once. A thread waits for the one connection;
/// `connect` is called only after it has said the token, and `note` is told
/// what happened (never the token).
pub fn open(
    stem: &Path,
    connect: Box<dyn FnOnce() -> Result<SocketStream, ExecError> + Send>,
    note: Box<dyn Fn(&str) + Send>,
) -> std::io::Result<Opened> {
    let token = new_token()?;
    // The name is not a secret; it only has to be new.
    let mut socket = stem.as_os_str().to_os_string();
    socket.push(format!("{}.sock", &new_token()?[..16]));
    let socket = PathBuf::from(socket);
    let _ = std::fs::remove_file(&socket);
    let listener = UnixListener::bind(&socket)?;
    std::fs::set_permissions(&socket, std::fs::Permissions::from_mode(0o600))?;
    listener.set_nonblocking(true)?;
    let handle = Arc::new(DisplayHandle {
        stop: AtomicBool::new(false),
        socket: socket.clone(),
        client: Mutex::new(None),
        inside: Mutex::new(None),
        finished: AtomicBool::new(false),
    });
    let worker = Arc::clone(&handle);
    let expected = token.clone();
    std::thread::Builder::new()
        .name("target-display".to_string())
        .spawn(move || {
            serve(
                &worker,
                listener,
                expected.as_bytes(),
                connect,
                note.as_ref(),
            );
            worker.close();
            worker.finished.store(true, Ordering::SeqCst);
        })?;
    Ok(Opened {
        handle,
        socket,
        token,
    })
}

fn serve(
    handle: &Arc<DisplayHandle>,
    listener: UnixListener,
    token: &[u8],
    connect: Box<dyn FnOnce() -> Result<SocketStream, ExecError> + Send>,
    note: &dyn Fn(&str),
) {
    let deadline = Instant::now() + TOKEN_WAIT;
    let mut client = loop {
        if handle.stopped() {
            return;
        }
        match listener.accept() {
            Ok((stream, _)) => break stream,
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                if Instant::now() >= deadline {
                    note("nobody connected in time");
                    return;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(error) => {
                note(&format!("cannot accept: {error}"));
                return;
            }
        }
    };
    // One chance: whatever this connection says, nobody else gets in.
    drop(listener);
    let _ = std::fs::remove_file(&handle.socket);
    if client.set_nonblocking(false).is_err() {
        return;
    }
    let said = first_line(&mut client);
    if !said.is_some_and(|line| same(&line, token)) {
        note("the first connection did not say the token; closed");
        let _ = client.shutdown(std::net::Shutdown::Both);
        return;
    }
    let _ = client.set_read_timeout(None);
    let inside = match connect() {
        Ok(inside) => inside,
        Err(error) => {
            note(&format!(
                "cannot reach the display in the workspace: {error:?}"
            ));
            let _ = client.shutdown(std::net::Shutdown::Both);
            return;
        }
    };
    let SocketStream {
        reader,
        writer,
        close,
    } = inside;
    let (Ok(to_inside), Ok(for_close)) = (client.try_clone(), client.try_clone()) else {
        close();
        return;
    };
    *handle
        .client
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(for_close);
    *handle
        .inside
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(close);
    if handle.stopped() {
        // Closed while the way in was being made.
        handle.close();
        return;
    }
    note("connected");
    let other = Arc::clone(handle);
    let outward = std::thread::Builder::new()
        .name("target-display-in".to_string())
        .spawn(move || {
            carry(to_inside, writer);
            other.close();
        });
    carry(reader, client);
    handle.close();
    if let Ok(outward) = outward {
        let _ = outward.join();
    }
    note("closed");
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    /// A directory of its own, and the stem of the sockets in it. Under
    /// `/tmp` and not the system's temporary directory, whose path alone
    /// can be most of what a socket path may be.
    fn dir(tag: &str) -> PathBuf {
        let dir = PathBuf::from(format!("/tmp/sx-d-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir.join("display-")
    }

    fn remove(stem: PathBuf) {
        let _ = std::fs::remove_dir_all(stem.parent().unwrap());
    }

    /// An "inside" that echoes what it is sent, and says when it was made
    /// and when it was closed.
    fn echo(
        made: mpsc::Sender<&'static str>,
    ) -> Box<dyn FnOnce() -> Result<SocketStream, ExecError> + Send> {
        Box::new(move || {
            let (ours, theirs) = UnixStream::pair().unwrap();
            let _ = made.send("made");
            let mut end = theirs.try_clone().unwrap();
            std::thread::spawn(move || {
                let mut buffer = [0u8; 1024];
                while let Ok(count) = end.read(&mut buffer) {
                    if count == 0 || end.write_all(&buffer[..count]).is_err() {
                        break;
                    }
                }
            });
            let closer = ours.try_clone().unwrap();
            Ok(SocketStream {
                reader: Box::new(ours.try_clone().unwrap()),
                writer: Box::new(ours),
                close: Box::new(move || {
                    let _ = closer.shutdown(std::net::Shutdown::Both);
                    let _ = made.send("closed");
                }),
            })
        })
    }

    fn quiet() -> Box<dyn Fn(&str) + Send> {
        Box::new(|_| {})
    }

    fn wait_finished(handle: &DisplayHandle) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !handle.finished() {
            assert!(Instant::now() < deadline, "the display thread did not end");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Connect, with the wait for an answer limited once and now: on some
    /// systems a socket the other side has closed takes no more settings.
    fn dial(socket: &Path) -> UnixStream {
        let stream = UnixStream::connect(socket).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        stream
    }

    /// Whether the other side closed the connection without sending
    /// anything more: its end is read, not merely nothing for a while.
    fn closed_silently(stream: &mut UnixStream) -> bool {
        let mut byte = [0u8; 1];
        match stream.read(&mut byte) {
            Ok(0) => true,
            Ok(_) => false,
            Err(error) => !matches!(
                error.kind(),
                std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
            ),
        }
    }

    #[test]
    fn the_token_opens_the_way_and_bytes_go_both_ways_until_it_is_closed() {
        let dir = dir("ok");
        let (made, seen) = mpsc::channel();
        let opened = open(&dir, echo(made), quiet()).unwrap();
        assert_eq!(opened.token.len(), 64);
        assert!(opened.token.bytes().all(|byte| byte.is_ascii_hexdigit()));
        let mode = std::fs::metadata(&opened.socket)
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);

        let mut client = dial(&opened.socket);
        client
            .write_all(format!("{}\n", opened.token).as_bytes())
            .unwrap();
        client.write_all(b"RFB 003.008\n").unwrap();
        let mut back = [0u8; 12];
        client.read_exact(&mut back).unwrap();
        assert_eq!(&back, b"RFB 003.008\n");
        assert_eq!(seen.recv_timeout(Duration::from_secs(5)).unwrap(), "made");
        // Once it is connected nobody else can come: the file is gone.
        assert!(!opened.socket.exists());
        assert!(UnixStream::connect(&opened.socket).is_err());

        opened.handle.close();
        assert!(closed_silently(&mut client));
        assert_eq!(seen.recv_timeout(Duration::from_secs(5)).unwrap(), "closed");
        wait_finished(&opened.handle);
        remove(dir);
    }

    #[test]
    fn a_wrong_token_no_token_and_a_slow_one_get_nothing_and_end_the_opening() {
        for (tag, say) in [
            ("wrong", Some("0".repeat(64) + "\n")),
            ("short", Some("abc\n".to_string())),
            ("no-line-end", Some("0".repeat(200))),
            ("silent", None),
        ] {
            let dir = dir(tag);
            let (made, seen) = mpsc::channel();
            let opened = open(&dir, echo(made), quiet()).unwrap();
            let mut client = dial(&opened.socket);
            if let Some(say) = say {
                let _ = client.write_all(say.as_bytes());
            }
            // Closed without a byte, and the way in was never made.
            assert!(closed_silently(&mut client), "{tag}");
            wait_finished(&opened.handle);
            assert!(seen.try_recv().is_err(), "{tag}");
            // The right token afterwards is too late: this opening is over.
            assert!(!opened.socket.exists(), "{tag}");
            assert!(UnixStream::connect(&opened.socket).is_err(), "{tag}");
            remove(dir);
        }
    }

    #[test]
    fn closing_before_anybody_comes_removes_the_file() {
        let dir = dir("early");
        let (made, seen) = mpsc::channel();
        let opened = open(&dir, echo(made), quiet()).unwrap();
        assert!(opened.socket.exists());
        opened.handle.close();
        wait_finished(&opened.handle);
        assert!(!opened.socket.exists());
        assert!(seen.try_recv().is_err());
        remove(dir);
    }

    #[test]
    fn the_inside_ending_closes_the_connection() {
        let dir = dir("inside-ends");
        let (ours, theirs) = UnixStream::pair().unwrap();
        let closer = ours.try_clone().unwrap();
        let connect: Box<dyn FnOnce() -> Result<SocketStream, ExecError> + Send> =
            Box::new(move || {
                Ok(SocketStream {
                    reader: Box::new(ours.try_clone().unwrap()),
                    writer: Box::new(ours),
                    close: Box::new(move || {
                        let _ = closer.shutdown(std::net::Shutdown::Both);
                    }),
                })
            });
        let opened = open(&dir, connect, quiet()).unwrap();
        let mut client = dial(&opened.socket);
        client
            .write_all(format!("{}\n", opened.token).as_bytes())
            .unwrap();
        let mut theirs = theirs;
        theirs.write_all(b"hello").unwrap();
        let mut back = [0u8; 5];
        client.read_exact(&mut back).unwrap();
        assert_eq!(&back, b"hello");
        // The emulator goes away.
        drop(theirs);
        assert!(closed_silently(&mut client));
        wait_finished(&opened.handle);
        remove(dir);
    }

    #[test]
    fn two_tokens_are_never_the_same_and_comparing_is_exact() {
        assert_ne!(new_token().unwrap(), new_token().unwrap());
        assert!(same(b"abc", b"abc"));
        assert!(!same(b"abc", b"abd"));
        assert!(!same(b"abc", b"abcd"));
        assert!(!same(b"", b"a"));
    }
}
