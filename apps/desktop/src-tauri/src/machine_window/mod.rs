//! The app's other way to start, `--machine-window LINE PICTURE`: the window
//! of one machine on a Linux host (design 0037 §6.3). The machine's helper
//! starts it, once for every window that is open; nobody else can.
//!
//! LINE and PICTURE are the numbers of two connected sockets that it got from
//! the helper. Over PICTURE it speaks with QEMU's remote display
//! (`host::display`): the picture, the keyboard and the pointer. Over LINE the
//! helper says when to come up and when to leave, and hears what the user did;
//! what is said there is written down in the helper
//! (`engine/vm/linux/src/window.rs`). It opens no file and no connection of its
//! own, and knows nothing of the runtime.

mod desk;
mod keys;
mod line;
mod typing;
mod view;
mod window;

use std::ffi::OsString;
use std::io;
use std::os::fd::{FromRawFd, OwnedFd, RawFd};
use std::os::unix::net::UnixStream;

const OPTION: &str = "--machine-window";

/// `None` when this is an ordinary start of the app; else the exit code.
pub fn asked_for(arguments: impl IntoIterator<Item = OsString>) -> Option<i32> {
    let arguments: Vec<_> = arguments.into_iter().skip(1).collect();
    if arguments.first()? != OPTION {
        return None;
    }
    let sockets = descriptors(&arguments[1..]).and_then(|[line, picture]| {
        // SAFETY: getppid cannot fail.
        let helper = unsafe { libc::getppid() };
        Ok((take(line, helper)?, take(picture, helper)?))
    });
    Some(match sockets {
        Ok((line, picture)) => window::run(line, picture),
        Err(why) => {
            eprintln!("{OPTION} is for the helper of a machine: {why}");
            2
        }
    })
}

fn descriptors(arguments: &[OsString]) -> Result<[RawFd; 2], String> {
    let number = |word: &OsString| {
        let number = word.to_str()?.parse::<RawFd>().ok()?;
        // The first three are not the helper's to give.
        (number > 2).then_some(number)
    };
    match arguments {
        [line, picture] if line != picture => number(line).zip(number(picture)),
        _ => None,
    }
    .map(|(line, picture)| [line, picture])
    .ok_or_else(|| "it takes the numbers of two descriptors".to_owned())
}

/// A socket that `helper` made is taken over; anything else is left alone.
fn take(fd: RawFd, helper: libc::pid_t) -> Result<UnixStream, String> {
    let ask = |name: libc::c_int, value: *mut libc::c_void, size: usize| {
        let mut length = size as libc::socklen_t;
        // SAFETY: `value` points to `size` bytes of the caller's.
        let answer = unsafe { libc::getsockopt(fd, libc::SOL_SOCKET, name, value, &mut length) };
        match answer {
            0 if length as usize == size => Ok(()),
            0 => Err(format!("descriptor {fd} answers strangely")),
            _ => Err(format!("descriptor {fd}: {}", io::Error::last_os_error())),
        }
    };
    let word = std::mem::size_of::<libc::c_int>();
    let (mut domain, mut kind): (libc::c_int, libc::c_int) = (0, 0);
    ask(libc::SO_DOMAIN, (&raw mut domain).cast(), word)?;
    ask(libc::SO_TYPE, (&raw mut kind).cast(), word)?;
    if (domain, kind) != (libc::AF_UNIX, libc::SOCK_STREAM) {
        return Err(format!("descriptor {fd} is another kind of socket"));
    }
    let mut peer = libc::ucred {
        pid: 0,
        uid: 0,
        gid: 0,
    };
    ask(
        libc::SO_PEERCRED,
        (&raw mut peer).cast(),
        std::mem::size_of::<libc::ucred>(),
    )?;
    if peer.pid != helper {
        return Err(format!("descriptor {fd} was not made by who started this"));
    }
    // SAFETY: it is open, and was given to this process for this alone.
    unsafe {
        // Not for whatever this process may start.
        libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC);
        Ok(UnixStream::from(OwnedFd::from_raw_fd(fd)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::fd::{AsRawFd, IntoRawFd};

    fn words(line: &str) -> Vec<OsString> {
        line.split_whitespace().map(OsString::from).collect()
    }

    #[test]
    fn an_ordinary_start_is_none_of_its_business() {
        assert_eq!(asked_for(words("")), None);
        assert_eq!(asked_for(words("app")), None);
        assert_eq!(asked_for(words("app --other --machine-window")), None);
    }

    #[test]
    fn only_two_numbers_will_do() {
        assert_eq!(descriptors(&words("11 12")), Ok([11, 12]));
        for wrong in [
            "", "11", "11 12 13", "11 11", "1 12", "-1 12", "a 12", "11 /x",
        ] {
            assert!(descriptors(&words(wrong)).is_err(), "{wrong}");
        }
        assert_eq!(asked_for(words("app --machine-window 11 11")), Some(2));
    }

    #[test]
    fn only_the_helpers_own_sockets_are_taken() {
        let me = std::process::id() as libc::pid_t;
        let (one, _other) = UnixStream::pair().expect("a pair");
        let fd = one.into_raw_fd();
        // From somebody else: left open.
        assert!(take(fd, me + 1).is_err());
        let taken = take(fd, me).expect("mine");
        // SAFETY: a plain fcntl on an open descriptor.
        let flags = unsafe { libc::fcntl(taken.as_raw_fd(), libc::F_GETFD) };
        assert_eq!(flags & libc::FD_CLOEXEC, libc::FD_CLOEXEC);

        let file = std::fs::File::open("/dev/null").expect("a file");
        assert!(take(file.as_raw_fd(), me).is_err());
        let (letters, _others) = std::os::unix::net::UnixDatagram::pair().expect("a pair");
        assert!(take(letters.as_raw_fd(), me).is_err());
        let tcp = std::net::TcpListener::bind("127.0.0.1:0").expect("a listener");
        assert!(take(tcp.as_raw_fd(), me).is_err());
    }
}
