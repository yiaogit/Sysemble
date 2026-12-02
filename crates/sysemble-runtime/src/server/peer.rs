//! Peer-user verification (`getpeereid` on macOS, `SO_PEERCRED` on Linux).
//!
//! The runtime accepts a connection only when the peer's effective uid equals
//! its own (contract K3, design 0005 §4.1). The pure decision lives in
//! [`peer_allowed`] so it can be unit-tested for both outcomes.

use std::io;
use std::os::unix::io::AsRawFd;
use std::os::unix::net::UnixStream;

/// The uid of this process.
pub fn current_uid() -> u32 {
    // SAFETY: `geteuid` has no preconditions and cannot fail.
    unsafe { libc::geteuid() }
}

/// The decision: same user passes, any other user is rejected.
pub fn peer_allowed(peer_uid: u32, own_uid: u32) -> bool {
    peer_uid == own_uid
}

/// Read the peer's effective uid from a connected Unix socket.
#[cfg(target_os = "macos")]
pub fn peer_uid(stream: &UnixStream) -> io::Result<u32> {
    let mut uid: libc::uid_t = 0;
    let mut gid: libc::gid_t = 0;
    // SAFETY: the stream is open and both pointers are valid for writes.
    let result = unsafe { libc::getpeereid(stream.as_raw_fd(), &mut uid, &mut gid) };
    if result != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(uid)
}

/// Read the peer's uid from a connected Unix socket.
#[cfg(target_os = "linux")]
pub fn peer_uid(stream: &UnixStream) -> io::Result<u32> {
    // SAFETY: `ucred` is plain old data and zero is a valid initial value.
    let mut credentials: libc::ucred = unsafe { std::mem::zeroed() };
    let mut length = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: the stream is open; the option buffer and length are valid.
    let result = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            &mut credentials as *mut libc::ucred as *mut libc::c_void,
            &mut length,
        )
    };
    if result != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(credentials.uid)
}

/// Other Unix hosts are not supported by the CI matrix; fail closed.
#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub fn peer_uid(_stream: &UnixStream) -> io::Result<u32> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "peer credential lookup is not implemented on this host",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn peer_user_same_passes_and_different_is_rejected() {
        assert!(peer_allowed(501, 501));
        assert!(!peer_allowed(501, 502));
        assert!(!peer_allowed(0, 501));
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn peer_uid_of_a_local_socketpair_is_this_process() {
        let (left, _right) = UnixStream::pair().expect("socketpair");
        let uid = peer_uid(&left).expect("peer uid");
        assert!(peer_allowed(uid, current_uid()));
    }
}
