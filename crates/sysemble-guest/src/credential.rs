//! `sysemble-guest credential get|store|erase`: the `git` credential helper
//! in a workspace (design 0016 §5).
//!
//! `get` hands `git`'s request to the credential socket the runtime
//! forwarded into the workspace and hands the answer back, byte for byte.
//! The value passes through this process's memory only: nothing is written
//! anywhere but to `git` on standard output. `store` and `erase` read the
//! request and do nothing, so that `git` keeps no copy.
//!
//! Without a socket (nothing attached) `get` answers nothing and `git` goes
//! on as if there were no helper.

use std::ffi::OsString;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::exit;

/// Where the runtime says the socket is; the runtime sets it on every
/// command it starts while a token is attached.
pub const SOCKET_ENV: &str = "SYSEMBLE_CREDENTIAL_SOCK";
/// Where it is when the variable is not there (a shell the agent opened
/// some other way).
pub const SOCKET_DEFAULT: &str = "/tmp/sysemble/credential.sock";
/// The most of a request that is passed on; the server refuses more.
const REQUEST_MAX_BYTES: usize = 8 * 1024;
const ANSWER_MAX_BYTES: usize = 64 * 1024;
const WAIT: Duration = Duration::from_secs(10);

pub fn main(args: Vec<OsString>) -> u8 {
    let Some(action) = args.first().and_then(|arg| arg.to_str()) else {
        eprintln!("error: missing action");
        eprintln!("{}", help());
        return exit::USAGE;
    };
    if args.len() > 1 {
        eprintln!("error: `credential {action}` takes no arguments");
        return exit::USAGE;
    }
    match action {
        "--help" | "-h" => {
            println!("{}", help());
            exit::OK
        }
        "get" => {
            let request = match read_request(&mut io::stdin().lock()) {
                Ok(request) => request,
                Err(error) => {
                    eprintln!("sysemble: cannot read the request: {error}");
                    return exit::OK;
                }
            };
            let socket = std::env::var_os(SOCKET_ENV)
                .filter(|value| !value.is_empty())
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from(SOCKET_DEFAULT));
            match ask(&socket, &request) {
                Ok(answer) => {
                    let mut out = io::stdout().lock();
                    let _ = out.write_all(&answer);
                    let _ = out.flush();
                }
                // Nothing attached, or the channel went: no answer, and git
                // carries on without one.
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => eprintln!("sysemble: no answer from the credential channel: {error}"),
            }
            exit::OK
        }
        "store" | "erase" => {
            let _ = read_request(&mut io::stdin().lock());
            exit::OK
        }
        other => {
            eprintln!("error: unknown action: {other}");
            eprintln!("{}", help());
            exit::USAGE
        }
    }
}

fn help() -> String {
    format!(
        "usage: sysemble-guest credential <get|store|erase>

The git credential helper in a Sysemble workspace. `get` asks the channel
at ${SOCKET_ENV} (default {SOCKET_DEFAULT}) and prints its answer; `store`
and `erase` keep nothing."
    )
}

/// `git`'s request: lines up to the first empty line or the end, at most
/// [`REQUEST_MAX_BYTES`]; it always leaves here ending in an empty line.
pub fn read_request(input: &mut dyn Read) -> io::Result<Vec<u8>> {
    let mut request = Vec::new();
    input
        .take(REQUEST_MAX_BYTES as u64 + 1)
        .read_to_end(&mut request)?;
    if request.len() > REQUEST_MAX_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "the request is longer than 8 KiB",
        ));
    }
    if let Some(end) = find(&request, b"\n\n") {
        request.truncate(end + 2);
    } else {
        if !request.is_empty() && !request.ends_with(b"\n") {
            request.push(b'\n');
        }
        request.push(b'\n');
    }
    Ok(request)
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

/// One request, one answer, one connection.
pub fn ask(socket: &Path, request: &[u8]) -> io::Result<Vec<u8>> {
    #[cfg(unix)]
    {
        let mut stream = std::os::unix::net::UnixStream::connect(socket)?;
        stream.set_read_timeout(Some(WAIT))?;
        stream.set_write_timeout(Some(WAIT))?;
        stream.write_all(request)?;
        let mut answer = Vec::new();
        stream
            .take(ANSWER_MAX_BYTES as u64)
            .read_to_end(&mut answer)?;
        Ok(answer)
    }
    #[cfg(not(unix))]
    {
        let _ = (socket, request);
        Err(io::Error::new(io::ErrorKind::Unsupported, "needs Unix"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_ends_at_its_empty_line_and_always_has_one() {
        let read = |text: &str| read_request(&mut text.as_bytes()).unwrap();
        assert_eq!(
            read("protocol=https\nhost=github.com\n\nignored\n"),
            b"protocol=https\nhost=github.com\n\n"
        );
        assert_eq!(
            read("protocol=https\nhost=github.com\n"),
            b"protocol=https\nhost=github.com\n\n"
        );
        assert_eq!(read("protocol=https"), b"protocol=https\n\n");
        assert_eq!(read(""), b"\n");
        let long = "x".repeat(REQUEST_MAX_BYTES + 1);
        assert!(read_request(&mut long.as_bytes()).is_err());
    }

    #[test]
    fn get_passes_the_request_and_the_answer_through_unchanged() {
        let dir = std::env::temp_dir().join(format!("sysemble-guest-cred-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let socket = dir.join("credential.sock");
        let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut got = Vec::new();
            let mut byte = [0u8; 1];
            while !got.ends_with(b"\n\n") {
                stream.read_exact(&mut byte).unwrap();
                got.push(byte[0]);
            }
            stream
                .write_all(b"username=x-access-token\npassword=tok-0123456789\n\n")
                .unwrap();
            got
        });
        let answer = ask(&socket, b"protocol=https\nhost=github.com\n\n").unwrap();
        assert_eq!(
            answer,
            b"username=x-access-token\npassword=tok-0123456789\n\n"
        );
        assert_eq!(
            server.join().unwrap(),
            b"protocol=https\nhost=github.com\n\n"
        );
        assert_eq!(
            ask(&dir.join("absent.sock"), b"\n").unwrap_err().kind(),
            io::ErrorKind::NotFound
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
