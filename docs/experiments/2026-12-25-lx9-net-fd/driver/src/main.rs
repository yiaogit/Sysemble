//! Runs the helper's own network code against a real QEMU, before the rest of
//! the helper exists. Not part of the product.
//!
//! `connect <socket>`      the helper's subcommand
//! `serve <spec.json>`     network + QEMU; a line of JSON on stdout for what happens; commands on stdin
//! `lx9 <spec.json> <out>` the runtime's forwarder at the other end of `serve --net-fd 3`
#![allow(dead_code)]

#[path = "../../../../../engine/vm/linux/src/connect.rs"]
mod connect;
#[path = "../../../../../engine/vm/linux/src/error.rs"]
mod error;
#[path = "../../../../../crates/sysemble-runtime/src/target/peer/net/mod.rs"]
mod forwarder;
#[path = "../../../../../engine/vm/linux/src/net/mod.rs"]
mod net;
#[path = "../../../../../engine/vm/linux/src/options.rs"]
mod options;
mod qmp;
#[path = "../../../../../engine/vm/linux/src/sys.rs"]
mod sys;

use std::io::{BufRead, Write};
use std::os::fd::AsRawFd;
use std::path::Path;
use std::time::{Duration, Instant};

use error::HelperError;
use options::{Mode, ServeOptions};
use serde_json::{json, Value};
use sys::os;

fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let words: Vec<&str> = arguments.iter().map(String::as_str).collect();
    let done = match words[..] {
        ["connect", socket] => connect::run(Path::new(socket)),
        ["serve", spec] => serve(&read(spec)),
        ["lx9", spec, out] => lx9(spec, &read(spec), out),
        _ => Err(HelperError::usage("connect, serve or lx9")),
    };
    std::process::exit(match done {
        Ok(code) => code,
        Err(error) => {
            sys::write_stderr(&format!("net-driver: error: {error}"));
            error.code
        }
    });
}

fn read(spec: &str) -> Value {
    serde_json::from_slice(&std::fs::read(spec).expect("a spec")).expect("JSON")
}

fn say(value: Value) {
    let mut out = std::io::stdout();
    let _ = writeln!(out, "{value}").and_then(|()| out.flush());
}

/// Lines from stdin, from a thread; `None` at its end.
fn commands() -> std::sync::mpsc::Receiver<Option<String>> {
    let (send, receive) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines() {
            let _ = send.send(line.ok());
        }
        let _ = send.send(None);
    });
    receive
}

fn serve(spec: &Value) -> Result<i32, HelperError> {
    let flag = |name: &str| spec[name].as_bool().unwrap_or(false);
    let options = ServeOptions {
        image_dir: "/unused".into(),
        state_dir: spec["state_dir"].as_str().expect("state_dir").into(),
        name: "trial".into(),
        repo: None,
        repo_read_only: false,
        cpus: 2,
        memory_mb: 2048,
        ready_timeout: Duration::from_secs(180),
        shutdown_timeout: Duration::from_secs(10),
        mac: None,
        mode: if flag("runner") {
            Mode::Runner
        } else {
            Mode::Env
        },
        egress_off: flag("egress_off"),
        extra_disks: Vec::new(),
        net_fd: spec["net_fd"].as_i64().map(|fd| fd as i32),
        control_stdin: true,
        json: false,
    };
    let programs = sys::Programs::find();
    net::check(&options, &programs)?;
    let begun = Instant::now();
    let mut network = net::Network::prepare(&options, &programs)?;
    let prepared = begun.elapsed();
    let (ours, theirs) = sys::stream_pair().expect("a pair");
    let mut arguments: Vec<_> = spec["qemu"]
        .as_array()
        .expect("qemu")
        .iter()
        .map(|word| os(word.as_str().expect("a word")))
        .collect();
    let netdev = network.qemu_arguments();
    arguments.extend(netdev.clone());
    arguments.extend([
        os("-chardev"),
        os(format!("socket,id=mon,fd={}", theirs.as_raw_fd())),
        os("-mon"),
        os("chardev=mon,mode=control"),
    ]);
    let mut inherit = network.inherited();
    inherit.push(theirs.as_raw_fd());
    let qemu = programs.qemu.expect("qemu");
    let mut child = sys::ManagedChild::spawn(
        "qemu",
        &qemu,
        &arguments,
        &inherit,
        &options.logs_dir().join("qemu.log"),
    )
    .expect("QEMU");
    drop(theirs);
    let mut monitor = qmp::Qmp::open(ours, Duration::from_secs(10))
        .map_err(|error| HelperError::vm(format!("{error}: {}", child.log_tail())))?;
    network.attach(&mut monitor)?;
    say(json!({
        "event": "attached",
        "netdev": netdev[1].to_string_lossy(),
        "prepare_ms": prepared.as_millis() as u64,
        "attached_ms": begun.elapsed().as_millis() as u64,
        "ssh_socket": network.ssh_socket().map(|path| path.to_string_lossy().into_owned()),
        "qemu": child.id(),
    }));
    let commands = commands();
    loop {
        match commands.recv_timeout(Duration::from_millis(20)) {
            Ok(Some(line)) => match line.split_once(' ') {
                Some(("human", rest)) => {
                    let answer = monitor.human(rest, Duration::from_secs(5));
                    say(json!({ "answer": format!("{answer:?}") }));
                }
                _ => {
                    let answer = monitor.execute(&line, None, Duration::from_secs(5));
                    say(json!({ "answer": format!("{answer:?}") }));
                }
            },
            Ok(None) => break,
            Err(_) => {}
        }
        if let Some(status) = child.poll() {
            let failure = network.failure();
            say(json!({ "event": "qemu-ended", "status": status.to_string(), "failure": failure }));
            break;
        }
        if let Some(failure) = network.failure() {
            say(json!({ "event": "network-failed", "reason": failure }));
            break;
        }
    }
    let begun = Instant::now();
    child.end(Duration::ZERO);
    network.close();
    say(json!({ "event": "closed", "ms": begun.elapsed().as_millis() as u64 }));
    Ok(0)
}

/// Every datagram socket of this process gets this send buffer: what a host
/// with a small `net.core.wmem_max` would give.
fn limit_send_buffers(size: libc::c_int) {
    for fd in 3..256 {
        // SAFETY: plain calls with valid pointers; most numbers are no socket.
        unsafe {
            let (mut kind, mut length) = (0, 4);
            let pointer = (&raw mut kind).cast();
            if libc::getsockopt(fd, libc::SOL_SOCKET, libc::SO_TYPE, pointer, &mut length) == 0
                && kind == libc::SOCK_DGRAM
            {
                libc::setsockopt(
                    fd,
                    libc::SOL_SOCKET,
                    libc::SO_SNDBUF,
                    (&raw const size).cast(),
                    4,
                );
            }
        }
    }
}

fn send_buffer(fd: i32) -> libc::c_int {
    let (mut size, mut length): (libc::c_int, _) = (0, 4);
    // SAFETY: valid pointers to an int and its size.
    unsafe {
        libc::getsockopt(
            fd,
            libc::SOL_SOCKET,
            libc::SO_SNDBUF,
            (&raw mut size).cast(),
            &mut length,
        )
    };
    size
}

fn lx9(spec_path: &str, spec: &Value, out: &str) -> Result<i32, HelperError> {
    use std::os::unix::process::CommandExt;
    const NET_FD: i32 = 3;
    let socket = Path::new(out).join("ssh.sock");
    let trace: Option<Box<dyn Write + Send>> = spec["trace"].as_str().map(|path| {
        Box::new(std::fs::File::create(path).expect("a trace")) as Box<dyn Write + Send>
    });
    let (forwarder, card) =
        forwarder::Forwarder::start_diagnosing(&socket, 22, trace, false).expect("a forwarder");
    if let Some(size) = spec["send_buffer"].as_i64() {
        limit_send_buffers(size as libc::c_int);
    }
    say(json!({ "event": "forwarder", "send_buffer": send_buffer(card.as_raw_fd()) }));
    let raw = card.as_raw_fd();
    let mut command = std::process::Command::new(std::env::current_exe().expect("this program"));
    command
        .args(["serve", spec_path])
        .stdin(std::process::Stdio::piped());
    // SAFETY: only dup2 and fcntl between fork and exec, as the runtime does it.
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
    let mut helper = command.spawn().expect("the helper");
    drop(card);
    let mut input = helper.stdin.take();
    let mut forwarder = Some(forwarder);
    let commands = commands();
    loop {
        match commands.recv_timeout(Duration::from_millis(50)) {
            Ok(Some(line)) => match line.as_str() {
                "stats" => {
                    let stats = forwarder.as_ref().map(forwarder::Forwarder::stats);
                    say(json!({ "stats": format!("{stats:?}") }));
                }
                "drop-forwarder" => {
                    forwarder = None;
                    say(json!({ "event": "forwarder-dropped" }));
                }
                other => {
                    if let Some(input) = &mut input {
                        let _ = writeln!(input, "{other}");
                    }
                }
            },
            Ok(None) => break,
            Err(_) => {}
        }
        if helper.try_wait().ok().flatten().is_some() && input.take().is_some() {
            say(json!({ "event": "helper-ended" }));
        }
    }
    drop(input);
    let status = helper.wait().expect("a status");
    say(json!({ "event": "end", "helper": status.to_string() }));
    Ok(0)
}
