//! Bytes between two descriptors, on whatever thread calls: the SSH bridge
//! joins many pairs in one loop, `connect` joins its stdin and stdout to one
//! socket.

use std::io;
use std::os::fd::RawFd;

const BUFFER: usize = 64 * 1024;
/// Descriptors we did not make (`connect`'s stdout) may be blocking, and their
/// mode is not ours to change: it is shared with whoever gave them to us. A
/// pipe that is ready takes this much without blocking.
const PIECE: usize = libc::PIPE_BUF;
const BROKEN: libc::c_short = libc::POLLERR | libc::POLLHUP | libc::POLLNVAL;

/// One direction. When the source ends, what is left is written and the sink is
/// told so (`SHUT_WR`), while the other direction goes on.
#[derive(Debug)]
pub struct Flow {
    from: End,
    to: End,
    buffer: Vec<u8>,
    start: usize,
    end: usize,
    source_ended: bool,
    done: bool,
}

/// A descriptor that somebody else keeps open for as long as the flow lives.
#[derive(Debug, Clone, Copy)]
struct End {
    fd: RawFd,
    socket: bool,
}

impl End {
    fn new(fd: RawFd) -> Self {
        // SAFETY: an all-zero `stat` is valid, and fstat only writes to it.
        let socket = unsafe {
            let mut found: libc::stat = std::mem::zeroed();
            libc::fstat(fd, &mut found) == 0 && found.st_mode & libc::S_IFMT == libc::S_IFSOCK
        };
        Self { fd, socket }
    }

    fn read(self, room: &mut [u8]) -> io::Result<usize> {
        // SAFETY: the pointer and the length describe `room`.
        result(unsafe {
            if self.socket {
                libc::recv(
                    self.fd,
                    room.as_mut_ptr().cast(),
                    room.len(),
                    libc::MSG_DONTWAIT,
                )
            } else {
                libc::read(self.fd, room.as_mut_ptr().cast(), room.len())
            }
        })
    }

    fn write(self, bytes: &[u8]) -> io::Result<usize> {
        // SAFETY: the pointer and the lengths stay within `bytes`.
        result(unsafe {
            if self.socket {
                libc::send(
                    self.fd,
                    bytes.as_ptr().cast(),
                    bytes.len(),
                    libc::MSG_DONTWAIT | libc::MSG_NOSIGNAL,
                )
            } else {
                libc::write(self.fd, bytes.as_ptr().cast(), bytes.len().min(PIECE))
            }
        })
    }

    fn shutdown(self, how: libc::c_int) {
        // SAFETY: a plain call; on anything but a connected socket it fails,
        // and then there is nobody to tell.
        unsafe { libc::shutdown(self.fd, how) };
    }
}

fn result(count: isize) -> io::Result<usize> {
    usize::try_from(count).map_err(|_| io::Error::last_os_error())
}

fn later(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
    )
}

impl Flow {
    /// Both descriptors must stay open until the flow is dropped.
    pub fn new(from: RawFd, to: RawFd) -> Self {
        Self {
            from: End::new(from),
            to: End::new(to),
            buffer: vec![0; BUFFER],
            start: 0,
            end: 0,
            source_ended: false,
            done: false,
        }
    }

    pub fn done(&self) -> bool {
        self.done
    }

    fn pending(&self) -> bool {
        self.start < self.end
    }

    /// What to wait for: the source, then the sink. The sink is watched even
    /// with nothing to write, because a sink that has gone ends the flow.
    pub fn interest(&self) -> [libc::pollfd; 2] {
        let reading = !self.done && !self.source_ended && !self.pending();
        [
            entry(if reading { self.from.fd } else { -1 }, libc::POLLIN),
            entry(
                if self.done { -1 } else { self.to.fd },
                if self.pending() { libc::POLLOUT } else { 0 },
            ),
        ]
    }

    /// Go on as far as possible without blocking; `ready` is `interest` after
    /// the poll.
    pub fn advance(&mut self, ready: &[libc::pollfd]) {
        if self.done {
            return;
        }
        let (source, sink) = (ready[0].revents, ready[1].revents);
        if sink & BROKEN != 0 {
            return self.sink_gone();
        }
        if source != 0 {
            match self.from.read(&mut self.buffer) {
                Ok(0) => self.source_ended = true,
                Ok(count) => (self.start, self.end) = (0, count),
                Err(error) if later(&error) => {}
                Err(_) => self.source_ended = true,
            }
        }
        if self.pending() && (sink & libc::POLLOUT != 0 || self.to.socket) {
            match self.to.write(&self.buffer[self.start..self.end]) {
                Ok(count) => self.start += count,
                Err(error) if later(&error) => {}
                Err(_) => return self.sink_gone(),
            }
        }
        if self.source_ended && !self.pending() {
            self.to.shutdown(libc::SHUT_WR);
            self.done = true;
        }
    }

    /// Nobody will read any more: tell the source, so that it does not wait for
    /// room that never comes.
    fn sink_gone(&mut self) {
        self.start = self.end;
        self.from.shutdown(libc::SHUT_RD);
        self.done = true;
    }
}

pub fn entry(fd: RawFd, events: libc::c_short) -> libc::pollfd {
    libc::pollfd {
        fd,
        events,
        revents: 0,
    }
}

/// `poll`, where an interrupted call counts as one that found nothing.
pub fn poll(entries: &mut [libc::pollfd], timeout_ms: libc::c_int) -> io::Result<()> {
    // SAFETY: the pointer and the count describe `entries`.
    let ready = unsafe {
        libc::poll(
            entries.as_mut_ptr(),
            entries.len() as libc::nfds_t,
            timeout_ms,
        )
    };
    if ready < 0 {
        for entry in entries {
            entry.revents = 0;
        }
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::Interrupted {
            return Err(error);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::os::fd::AsRawFd;
    use std::os::unix::net::UnixStream;

    fn turn(flow: &mut Flow) {
        let mut entries = flow.interest();
        poll(&mut entries, 0).expect("a poll");
        flow.advance(&entries);
    }

    #[test]
    fn a_blocking_pipe_that_is_full_does_not_block_the_caller() {
        let (mut near, from) = UnixStream::pair().expect("a pair");
        let (mut reader, to) = io::pipe().expect("a pipe");
        let mut flow = Flow::new(from.as_raw_fd(), to.as_raw_fd());
        near.set_nonblocking(true).expect("a mode");
        let mut sent = 0;
        for _ in 0..200 {
            // Nobody reads; at some point nothing more is taken.
            sent += near.write(&[7; 4096]).unwrap_or(0);
            turn(&mut flow);
        }
        drop(near);
        let received = std::thread::spawn(move || {
            let mut all = Vec::new();
            reader.read_to_end(&mut all).expect("the end");
            all.len()
        });
        while !flow.done() {
            turn(&mut flow);
        }
        drop(to);
        assert_eq!(received.join().expect("no panic"), sent);
    }

    #[test]
    fn a_sink_that_has_gone_ends_the_flow_and_the_source_hears_of_it() {
        let (mut near, from) = UnixStream::pair().expect("a pair");
        let (to, far) = UnixStream::pair().expect("a pair");
        let mut flow = Flow::new(from.as_raw_fd(), to.as_raw_fd());
        turn(&mut flow);
        assert!(!flow.done());
        drop(far);
        turn(&mut flow);
        assert!(flow.done());
        assert!(near.write(b"for nobody").is_err());
        assert_eq!(flow.interest().map(|entry| entry.fd), [-1, -1]);
    }

    #[test]
    fn a_source_that_only_stops_sending_keeps_its_own_way_back() {
        let (near, from) = UnixStream::pair().expect("a pair");
        let (to, mut far) = UnixStream::pair().expect("a pair");
        let mut flow = Flow::new(from.as_raw_fd(), to.as_raw_fd());
        let mut back = Flow::new(to.as_raw_fd(), from.as_raw_fd());
        (&near).write_all(b"over").expect("room");
        near.shutdown(std::net::Shutdown::Write).expect("an end");
        for _ in 0..3 {
            turn(&mut flow);
            turn(&mut back);
        }
        assert!(flow.done() && !back.done());
        let mut heard = String::new();
        far.read_to_string(&mut heard).expect("the end");
        assert_eq!(heard, "over");
        far.write_all(b"and").expect("room");
        turn(&mut back);
        let mut answer = [0; 3];
        (&near).read_exact(&mut answer).expect("the answer");
        assert_eq!(&answer, b"and");
    }
}
