//! `connect <socket>`: join stdin and stdout to the machine's SSH socket. `ssh`
//! runs it as its ProxyCommand, so stdout carries nothing but the guest's bytes.

use std::io;
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::net::UnixStream;
use std::path::Path;

use crate::error::HelperError;
use crate::net::relay::{self, Flow};

pub fn run(socket: &Path) -> Result<i32, HelperError> {
    let stream = UnixStream::connect(socket).map_err(|error| refused(socket, &error))?;
    join(libc::STDIN_FILENO, libc::STDOUT_FILENO, &stream)
        .map_err(|error| HelperError::guest(format!("{}: {error}", socket.display())))?;
    Ok(0)
}

fn refused(socket: &Path, error: &io::Error) -> HelperError {
    let reason = match error.kind() {
        io::ErrorKind::NotFound => "there is no such socket; is the machine running?".to_owned(),
        io::ErrorKind::ConnectionRefused => {
            "nobody answers on this socket; the machine has stopped".to_owned()
        }
        _ => error.to_string(),
    };
    HelperError::environment(format!("{}: {reason}", socket.display()))
}

/// Until the far side has closed and its last byte is written, or nobody reads
/// `output` any more. The end of `input` alone only closes that direction.
fn join(input: RawFd, output: RawFd, stream: &UnixStream) -> io::Result<()> {
    let mut there = Flow::new(input, stream.as_raw_fd());
    let mut back = Flow::new(stream.as_raw_fd(), output);
    while !back.done() {
        let [a, b] = there.interest();
        let [c, d] = back.interest();
        let mut entries = [a, b, c, d];
        relay::poll(&mut entries, -1)?;
        there.advance(&entries[..2]);
        back.advance(&entries[2..]);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sys::tests::TempDir;
    use std::io::{PipeReader, PipeWriter, Read, Write};
    use std::net::Shutdown;
    use std::os::unix::net::UnixListener;
    use std::thread::JoinHandle;

    /// `join` between two pipes, as `ssh` starts it, and its far side.
    fn start() -> (
        PipeWriter,
        PipeReader,
        UnixStream,
        JoinHandle<io::Result<()>>,
    ) {
        let (input, stdin) = io::pipe().expect("a pipe");
        let (stdout, output) = io::pipe().expect("a pipe");
        let (near, far) = UnixStream::pair().expect("a pair");
        let thread = std::thread::spawn(move || join(input.as_raw_fd(), output.as_raw_fd(), &near));
        (stdin, stdout, far, thread)
    }

    fn all(mut stream: impl Read) -> Vec<u8> {
        let mut found = Vec::new();
        stream.read_to_end(&mut found).expect("the end");
        found
    }

    fn numbers(length: usize) -> Vec<u8> {
        (0..length).map(|place| (place % 251) as u8).collect()
    }

    #[test]
    fn the_end_of_stdin_is_passed_on_and_the_answer_still_arrives() {
        let (mut stdin, stdout, mut far, thread) = start();
        stdin.write_all(b"question").expect("room");
        drop(stdin);
        assert_eq!(all(&far), b"question");
        far.write_all(b"answer").expect("room");
        drop(far);
        assert_eq!(all(stdout), b"answer");
        thread.join().expect("no panic").expect("a clean end");
    }

    #[test]
    fn it_ends_with_the_far_side_even_if_stdin_stays_open() {
        let (stdin, stdout, far, thread) = start();
        drop(far);
        thread.join().expect("no panic").expect("a clean end");
        assert_eq!(all(stdout), b"");
        drop(stdin);
    }

    /// Whoever writes a lot before reading anything would stop for ever if a
    /// full stdout held up stdin.
    #[test]
    fn a_full_stdout_does_not_hold_up_stdin() {
        let (mut stdin, stdout, far, thread) = start();
        const SIZE: usize = 4 << 20;
        let mut out = far.try_clone().expect("a second handle");
        let sending = std::thread::spawn(move || {
            out.write_all(&numbers(SIZE)).expect("room");
            out.shutdown(Shutdown::Write).expect("an end");
        });
        let receiving = std::thread::spawn(move || all(&far));
        stdin.write_all(&numbers(SIZE)).expect("room");
        drop(stdin);
        assert!(receiving.join().expect("no panic") == numbers(SIZE));
        assert!(all(stdout) == numbers(SIZE));
        sending.join().expect("no panic");
        thread.join().expect("no panic").expect("a clean end");
    }

    #[test]
    fn a_closed_stdout_is_an_ordinary_end() {
        for says_something in [true, false] {
            let (stdin, stdout, mut far, thread) = start();
            drop(stdout);
            if says_something {
                let _ = far.write_all(b"nobody reads this");
            }
            thread.join().expect("no panic").expect("a clean end");
            drop(stdin);
        }
    }

    #[test]
    fn non_blocking_stdio_works_too() {
        let (stdin, input) = UnixStream::pair().expect("a pair");
        let (mut stdout, output) = io::pipe().expect("a pipe");
        input.set_nonblocking(true).expect("a mode");
        // SAFETY: a plain call on an open descriptor.
        unsafe { libc::fcntl(output.as_raw_fd(), libc::F_SETFL, libc::O_NONBLOCK) };
        let (near, mut far) = UnixStream::pair().expect("a pair");
        let thread = std::thread::spawn(move || join(input.as_raw_fd(), output.as_raw_fd(), &near));
        let sending = std::thread::spawn(move || {
            far.write_all(&numbers(1 << 20)).expect("room");
            far.shutdown(Shutdown::Write).expect("an end");
            all(&far)
        });
        let mut first = [0; 10];
        stdout.read_exact(&mut first).expect("the first bytes");
        (&stdin).write_all(b"late").expect("room");
        stdin.shutdown(Shutdown::Write).expect("an end");
        let rest = all(stdout);
        assert!([&first[..], &rest[..]].concat() == numbers(1 << 20));
        thread.join().expect("no panic").expect("a clean end");
        let heard = sending.join().expect("no panic");
        assert!(b"late".starts_with(&heard[..]), "{heard:?}");
    }

    #[test]
    fn a_socket_that_is_missing_or_dead_is_exit_3_and_one_line() {
        let directory = TempDir::new("connect");
        let path = directory.0.join("x.sock");
        let missing = run(&path).expect_err("no socket");
        drop(UnixListener::bind(&path).expect("a socket file nobody serves"));
        let dead = run(&path).expect_err("nobody there");
        let long = run(&directory.0.join("x".repeat(120))).expect_err("too long");
        for error in [&missing, &dead, &long] {
            assert_eq!(error.code, 3);
            assert!(error.message.contains("/x") && !error.message.contains('\n'));
        }
        assert_ne!(missing.message, dead.message);
    }
}
