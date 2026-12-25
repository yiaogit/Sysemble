//! `cable <ssh socket> <program> <arguments>...`: starts the program with the
//! runtime's forwarder, unchanged, at the other end of its descriptor 3, the
//! way the runtime does it. Stdin, stdout and stderr are the program's own.
//! Not part of the product.
#![allow(dead_code)]

#[path = "../../../../../crates/sysemble-runtime/src/target/peer/net/mod.rs"]
mod forwarder;

use std::os::fd::AsRawFd;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::Command;

const NET_FD: i32 = 3;

fn main() {
    let arguments: Vec<_> = std::env::args_os().skip(1).collect();
    let (kept, card) = forwarder::Forwarder::start_diagnosing(Path::new(&arguments[0]), 22, None, false)
        .expect("a forwarder");
    let raw = card.as_raw_fd();
    let mut command = Command::new(&arguments[1]);
    command.args(&arguments[2..]);
    // SAFETY: only fcntl and dup2 between fork and exec, as the runtime does it.
    unsafe {
        command.pre_exec(move || {
            let done = if raw == NET_FD {
                libc::fcntl(raw, libc::F_SETFD, 0)
            } else {
                libc::dup2(raw, NET_FD)
            };
            if done < 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let mut child = command.spawn().expect("the program");
    drop(card);
    let status = child.wait().expect("a status");
    eprintln!("cable: {:?}", kept.stats());
    drop(kept);
    std::process::exit(status.code().unwrap_or(99));
}
