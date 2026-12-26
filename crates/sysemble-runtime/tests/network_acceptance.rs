//! Port forwards, a target that reaches out, and sound, through the socket
//! (design 0029). The guests are stand-ins: behind the workspace's address
//! an echo server on the loopback, behind a peer target's card a few lines
//! of TCP.

mod support;
mod val_support;

use std::fs;
use std::io::{Read, Write};
use std::net::{Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::os::unix::net::UnixDatagram;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};
use support::*;
use sysemble_api::{Lang, THIS_COMPUTER};
use sysemble_runtime::supervisor::forwards::ForwardEnd;
use sysemble_runtime::supervisor::{Supervisor, SupervisorConfig};
use sysemble_runtime::target::peer::fake::FakePeerHost;
use sysemble_runtime::target::FakeTarget;
use sysemble_runtime::InProcessIdentity;

const PEER: &str = "apiVersion: sysemble.dev/target/v1\nimage: images/a.img\narch: aarch64\nbackend: peer\nmemory_mb: 512\n";

/// What the runtime connected to: address and port, in order.
type Dialled = Arc<Mutex<Vec<(Ipv4Addr, u16)>>>;

struct Bench {
    fixture: Fixture,
    runtime: sysemble_runtime::RuntimeHandle,
    host: FakePeerHost,
    client: Client,
    dialled: Dialled,
    /// Why the guest's own address does not answer; `None` when it does.
    unanswered: Arc<Mutex<Option<std::io::ErrorKind>>>,
}

/// A server that sends back what it gets.
fn echo() -> u16 {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            std::thread::spawn(move || {
                let mut from = stream.try_clone().unwrap();
                let _ = std::io::copy(&mut from, &mut stream);
                let _ = stream.shutdown(Shutdown::Write);
            });
        }
    });
    port
}

impl Bench {
    fn new(tag: &str) -> Bench {
        Bench::with(tag, |_| {})
    }

    fn with(tag: &str, change: impl FnOnce(&mut SupervisorConfig)) -> Bench {
        let fixture = Fixture::new(tag);
        let host = FakePeerHost::new();
        let dialled: Dialled = Arc::default();
        let guest = echo();
        let mut config = fixture
            .config()
            .with_peer_host(Arc::new(host.clone()))
            .with_target_driver(Arc::new(FakeTarget::new()));
        config.display_without_desktop = true;
        let unanswered: Arc<Mutex<Option<std::io::ErrorKind>>> = Arc::default();
        config.forward_dial = Some({
            let dialled = Arc::clone(&dialled);
            let unanswered = Arc::clone(&unanswered);
            Arc::new(move |address, port| {
                dialled.lock().unwrap().push((address, port));
                if let Some(why) = *unanswered.lock().unwrap() {
                    return Err(why.into());
                }
                TcpStream::connect((Ipv4Addr::LOCALHOST, guest))
            })
        });
        change(&mut config);
        let runtime = fixture.start_with(config, true, false, None);
        let client = Client::new(runtime.socket_path());
        fs::create_dir_all(fixture.repo.join("images")).unwrap();
        fs::write(fixture.repo.join("images/a.img"), vec![7u8; 8192]).unwrap();
        let bench = Bench {
            fixture,
            runtime,
            host,
            client,
            dialled,
            unanswered,
        };
        bench.up();
        bench
    }

    fn up(&self) {
        let waited = self.client.up("dev", &self.fixture.repo, json!({}));
        assert_eq!(waited["result"]["state"], "succeeded", "{waited}");
    }

    fn supervisor(&self) -> Arc<Supervisor> {
        Arc::clone(self.runtime.runtime().supervisor().expect("a supervisor"))
    }

    fn write(&self, name: &str, text: &str) {
        fs::write(self.fixture.repo.join(name), text).unwrap();
    }

    /// The agent asks over the socket; the user's own hand is the app, which
    /// is in the runtime's process. Whoever says on the socket that they are
    /// the user is asked for an approval like anybody else.
    fn ask(&self, actor: &str, method: &str, params: Value) -> Value {
        if actor != "user" {
            return self.client.call_as(method, params, actor);
        }
        let answer = self.runtime.runtime().call_in_process_in(
            method,
            params,
            InProcessIdentity::User,
            Some(Lang::En),
        );
        match answer {
            Ok(result) => json!({"result": result}),
            Err(error) => json!({"error": error.into_body()}),
        }
    }

    /// Opened by the user, in the app.
    fn open(&self, params: Value) -> u16 {
        let method = if params.get("name").is_some() {
            "target.forward"
        } else {
            "env.forward"
        };
        let mut asked = json!({"env": "dev", "action": "add"});
        asked
            .as_object_mut()
            .unwrap()
            .extend(params.as_object().unwrap().clone());
        let answer = self.ask("user", method, asked);
        let forward = &ok(&answer)["forward"];
        assert_eq!(forward["host"], "127.0.0.1");
        assert_eq!(forward["by"], "user");
        forward["host_port"].as_u64().unwrap() as u16
    }

    fn forwards(&self) -> Vec<Value> {
        let answer = self.ask("agent", "forward.list", json!({}));
        ok(&answer)["forwards"].as_array().unwrap().clone()
    }

    /// The history's rows about forwards: actor, method, summary.
    fn rows(&self) -> Vec<(String, String, String)> {
        oplog(self.fixture.home.path())
            .iter()
            .filter(|row| {
                row["method"]
                    .as_str()
                    .is_some_and(|method| method.ends_with(".forward"))
            })
            .map(|row| {
                assert_eq!(row["target"], "dev", "{row}");
                let text = |field: &str| row[field].as_str().unwrap().to_string();
                (text("actor"), text("method"), text("summary"))
            })
            .collect()
    }

    fn held(&self, answer: &Value, gate: &str) -> String {
        assert_eq!(error_code(answer), "SYSEMBLE_APPROVAL_REQUIRED", "{answer}");
        assert_eq!(answer["error"]["details"]["gate"], gate, "{answer}");
        answer["error"]["details"]["job"]
            .as_str()
            .unwrap()
            .to_string()
    }

    fn approve(&self, job: &str) -> Value {
        let decided = self.ask(
            "user",
            "approval.decide",
            json!({"job": job, "decision": "approve"}),
        );
        assert!(decided.get("error").is_none(), "{decided}");
        self.client.wait_job(job, 30)["result"].clone()
    }
}

fn ok(frame: &Value) -> &Value {
    assert!(frame.get("result").is_some(), "expected result: {frame}");
    &frame["result"]
}

fn refused(port: u16) -> bool {
    TcpStream::connect((Ipv4Addr::LOCALHOST, port)).is_err()
}

/// Something said through `port` comes back.
fn talk(port: u16) -> TcpStream {
    let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    stream.write_all(b"are you there?").unwrap();
    let mut back = [0u8; 14];
    stream.read_exact(&mut back).unwrap();
    assert_eq!(&back, b"are you there?");
    stream
}

/// A port nobody is on.
fn free_port() -> u16 {
    TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

// ---- forwards into a workspace ---------------------------------------------

#[test]
fn an_agents_forward_waits_for_the_user_and_opens_once_approved() {
    let bench = Bench::new("fwd-agent");
    let port = free_port();
    let asked = json!({"env": "dev", "action": "add", "guest_port": 8000, "host_port": port});
    // The gate is on without anybody having saved a rule.
    let answer = bench.ask("agent", "env.forward", asked.clone());
    let job = bench.held(&answer, "forward");
    assert!(refused(port), "nothing listens while it waits");
    assert!(bench.forwards().is_empty());
    // Asked again, the same request.
    let again = bench.ask("agent", "env.forward", asked.clone());
    assert_eq!(bench.held(&again, "forward"), job);
    let listed = bench.ask("agent", "approval.list", json!({}));
    let waiting = &ok(&listed)["approvals"][0];
    assert_eq!(waiting["gate"], "forward");
    assert_eq!(waiting["env"], "dev");
    assert_eq!(
        waiting["summary"],
        format!("open 127.0.0.1:{port} on {THIS_COMPUTER} to port 8000 of workspace dev")
    );
    assert!(waiting["expires_at"].as_str() > waiting["requested_at"].as_str());

    let done = bench.approve(&job);
    assert_eq!(done["state"], "succeeded", "{done}");
    let forward = &done["result"]["forward"];
    assert_eq!(forward["host_port"], port, "{done}");
    assert_eq!(forward["by"], "agent");
    drop(talk(port));
    let address = ok(&bench.client.call("env.status", json!({"env": "dev"})))["address"]
        .as_str()
        .unwrap()
        .parse::<Ipv4Addr>()
        .unwrap();
    assert_eq!(*bench.dialled.lock().unwrap(), [(address, 8000)]);

    // Open already: nothing to wait for. Closing: neither.
    let same = bench.ask("agent", "env.forward", asked);
    assert_eq!(ok(&same)["changed"], false, "{same}");
    let closed = bench.ask(
        "agent",
        "env.forward",
        json!({"env": "dev", "action": "remove", "host_port": port}),
    );
    assert_eq!(ok(&closed)["forward"]["guest_port"], 8000, "{closed}");
    assert!(refused(port));
    let missing = bench.ask(
        "agent",
        "env.forward",
        json!({"env": "dev", "action": "remove", "host_port": port}),
    );
    assert_eq!(error_code(&missing), "SYSEMBLE_NOT_FOUND");

    let rows = bench.rows();
    let said = |summary: String| {
        rows.iter().any(|row| {
            *row == (
                "agent".to_string(),
                "env.forward".to_string(),
                summary.clone(),
            )
        })
    };
    assert!(
        said(format!("forward: add 127.0.0.1:{port} -> 8000 (approved)")),
        "{rows:?}"
    );
    assert!(
        said(format!("forward: remove 127.0.0.1:{port} -> 8000")),
        "{rows:?}"
    );
    assert!(
        rows.iter().all(|row| !row.2.contains("are you there")),
        "what is carried is not written down"
    );
}

#[test]
fn a_denied_forward_and_one_whose_port_was_taken_meanwhile_open_nothing() {
    let bench = Bench::new("fwd-deny");
    let port = free_port();
    let asked = json!({"env": "dev", "action": "add", "guest_port": 8000, "host_port": port});
    let job = bench.held(&bench.ask("agent", "env.forward", asked.clone()), "forward");
    let denied = bench.ask(
        "user",
        "approval.decide",
        json!({"job": job, "decision": "deny"}),
    );
    assert_eq!(ok(&denied)["state"], "failed");
    assert!(refused(port));

    let job = bench.held(&bench.ask("agent", "env.forward", asked.clone()), "forward");
    let taken = TcpListener::bind((Ipv4Addr::LOCALHOST, port)).unwrap();
    let done = bench.approve(&job);
    assert_eq!(done["state"], "failed", "{done}");
    assert_eq!(done["error"]["code"], "SYSEMBLE_BUSY", "{done}");
    drop(taken);

    // The user took over while it waited.
    let job = bench.held(&bench.ask("agent", "env.forward", asked.clone()), "forward");
    ok(&bench.ask("user", "env.takeover", json!({"env": "dev"})));
    let done = bench.approve(&job);
    assert_eq!(done["error"]["code"], "SYSEMBLE_USER_IN_CONTROL", "{done}");
    // And under the user's control an agent does not get to ask.
    let answer = bench.ask("agent", "env.forward", asked);
    assert_eq!(error_code(&answer), "SYSEMBLE_USER_IN_CONTROL");
    assert!(bench.forwards().is_empty());
}

#[test]
fn the_user_opens_one_at_once_on_the_loopback_and_nowhere_else() {
    let bench = Bench::new("fwd-user");
    let port = bench.open(json!({"guest_port": 80}));
    drop(talk(port));
    // Hard rule: no other address, and no way to ask for one.
    let elsewhere = SocketAddr::from(([127, 0, 0, 2], port));
    assert!(TcpStream::connect_timeout(&elsewhere, Duration::from_millis(500)).is_err());
    for (field, value) in [
        ("host", json!("0.0.0.0")),
        ("address", json!("0.0.0.0")),
        ("bind", json!("::")),
        ("host_port", json!(80)),
        ("host_port", json!(1023)),
        ("host_port", json!(65536)),
        ("guest_port", json!(0)),
        ("guest_port", json!(null)),
    ] {
        let mut params = json!({"env": "dev", "action": "add", "guest_port": 80});
        params[field] = value;
        let answer = bench.ask("user", "env.forward", params);
        assert_eq!(
            error_code(&answer),
            "SYSEMBLE_INVALID_ARGUMENT",
            "{field}: {answer}"
        );
    }
    let nameless = bench.ask(
        "user",
        "env.forward",
        json!({"env": "dev", "action": "remove"}),
    );
    assert_eq!(error_code(&nameless), "SYSEMBLE_INVALID_ARGUMENT");

    // Taken: by a forward of the same machine, and by somebody else.
    let other = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    for taken in [port, other.local_addr().unwrap().port()] {
        let answer = bench.ask(
            "user",
            "env.forward",
            json!({"env": "dev", "action": "add", "guest_port": 81, "host_port": taken}),
        );
        assert_eq!(error_code(&answer), "SYSEMBLE_BUSY", "{answer}");
    }

    let status = bench.client.call("env.status", json!({"env": "dev"}));
    assert_eq!(ok(&status)["forwards"], json!(bench.forwards()));
    assert_eq!(bench.forwards().len(), 1);
    assert_eq!(bench.forwards()[0]["target"], Value::Null);
    assert_eq!(
        bench.rows()[0],
        (
            "user".to_string(),
            "env.forward".to_string(),
            format!("forward: add 127.0.0.1:{port} -> 80")
        )
    );
    // Sixteen into one machine.
    for guest_port in 1..16 {
        bench.open(json!({"guest_port": guest_port}));
    }
    let answer = bench.ask(
        "user",
        "env.forward",
        json!({"env": "dev", "action": "add", "guest_port": 99}),
    );
    assert_eq!(error_code(&answer), "SYSEMBLE_BUDGET_EXCEEDED");
}

/// A server in the workspace that listens on `localhost` alone (many do, out
/// of the box) refuses a connection to the workspace's address.
#[test]
fn a_server_on_the_workspaces_loopback_alone_is_reached_over_ssh() {
    let bench = Bench::new("fwd-loopback");
    // The workspace of the stand-in executor is this host.
    let server = echo();
    *bench.unanswered.lock().unwrap() = Some(std::io::ErrorKind::ConnectionRefused);
    let sockets = || {
        let mine = format!("fwd-{}-", std::process::id());
        fs::read_dir(sysemble_runtime::exec::ssh::control_dir())
            .map(|entries| {
                entries
                    .flatten()
                    .filter(|entry| entry.file_name().to_string_lossy().starts_with(&mine))
                    .count()
            })
            .unwrap_or(0)
    };
    let port = bench.open(json!({"guest_port": server}));
    assert_eq!(sockets(), 0, "no connection before it is needed");
    let first = talk(port);
    let second = talk(port);
    assert_eq!(sockets(), 1, "one connection carries both");
    drop((first, second));
    ok(&bench.ask(
        "user",
        "env.forward",
        json!({"env": "dev", "action": "remove", "host_port": port}),
    ));
    assert!(refused(port));
    assert!(
        wait_until(Duration::from_secs(5), || sockets() == 0),
        "its socket file is gone with it"
    );
}

/// macOS answers an app that may not reach the local network as if there were
/// no way to the guest; SSH gets there all the same. What says nothing of the
/// kind is not tried twice.
#[test]
fn where_the_system_keeps_the_app_off_the_local_network_ssh_carries_the_forward() {
    let bench = Bench::new("fwd-kept-off");
    let server = echo();
    let port = bench.open(json!({"guest_port": server}));
    for why in [
        std::io::ErrorKind::HostUnreachable,
        std::io::ErrorKind::NetworkUnreachable,
        std::io::ErrorKind::PermissionDenied,
    ] {
        *bench.unanswered.lock().unwrap() = Some(why);
        drop(talk(port));
    }
    *bench.unanswered.lock().unwrap() = Some(std::io::ErrorKind::TimedOut);
    let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let mut rest = Vec::new();
    let _ = stream.read_to_end(&mut rest);
    assert!(rest.is_empty());
    assert!(!refused(port), "the forward itself stays open");
}

#[test]
fn whatever_ends_the_machines_start_or_the_users_control_closes_its_forwards() {
    let bench = Bench::new("fwd-ends");
    let checkpoint = bench
        .client
        .call("env.checkpoint", json!({"env": "dev", "label": "c"}));
    let checkpoint = ok(&checkpoint)["checkpoint"].as_str().unwrap().to_string();
    let closed_by = |why: &str, end: &dyn Fn()| {
        let port = bench.open(json!({"guest_port": 80}));
        let mut open = talk(port);
        end();
        assert!(refused(port), "{why}");
        let mut rest = Vec::new();
        let _ = open.read_to_end(&mut rest);
        assert!(rest.is_empty());
        assert!(bench.forwards().is_empty(), "{why}");
        let last = bench.rows().pop().unwrap();
        assert_eq!(
            last,
            (
                "system".to_string(),
                "env.forward".to_string(),
                format!("forward: closed 127.0.0.1:{port} -> 80 ({why})")
            )
        );
    };
    let user = |method: &str, params: Value| {
        ok(&bench.ask("user", method, params));
    };
    // A checkpoint is not an end: the machine goes on where it was.
    let port = bench.open(json!({"guest_port": 80}));
    user("env.checkpoint", json!({"env": "dev", "label": "d"}));
    drop(talk(port));
    user(
        "env.forward",
        json!({"env": "dev", "action": "remove", "host_port": port}),
    );

    closed_by("the machine is stopped", &|| {
        user(
            "env.restore",
            json!({"env": "dev", "checkpoint": checkpoint}),
        )
    });
    closed_by("the machine is stopped", &|| {
        user("env.reset", json!({"env": "dev"}))
    });
    closed_by("the workspace is handed back", &|| {
        user("env.takeover", json!({"env": "dev"}));
        user("env.handback", json!({"env": "dev"}));
    });
    // For the package that puts a machine away with its memory.
    closed_by("the machine is suspended", &|| {
        bench
            .supervisor()
            .close_forwards("dev", None, ForwardEnd::Suspend)
    });
    closed_by("the machine is stopped", &|| {
        user("env.down", json!({"env": "dev"}))
    });
    let answer = bench.ask(
        "user",
        "env.forward",
        json!({"env": "dev", "action": "add", "guest_port": 80}),
    );
    assert_eq!(error_code(&answer), "SYSEMBLE_BUSY", "{answer}");
    bench.up();
    assert!(bench.forwards().is_empty(), "none comes back by itself");

    // The machine goes away without anybody asking.
    closed_by("the machine has gone", &|| {
        let status = bench.client.call("env.status", json!({"env": "dev"}));
        let pid = ok(&status)["helper"]["pid"].as_i64().unwrap() as i32;
        // SAFETY: the pid of the stand-in helper this test started.
        unsafe { libc::kill(pid, libc::SIGKILL) };
        assert!(wait_until(Duration::from_secs(10), || {
            bench
                .rows()
                .last()
                .is_some_and(|row| row.2.contains("has gone"))
        }));
    });
}

#[test]
fn nothing_listens_after_the_runtime() {
    let bench = Bench::new("fwd-exit");
    let port = bench.open(json!({"guest_port": 80}));
    let mut open = talk(port);
    bench.runtime.shutdown();
    assert!(refused(port));
    let mut rest = Vec::new();
    let _ = open.read_to_end(&mut rest);
    assert!(bench
        .rows()
        .last()
        .is_some_and(|row| row.2.contains("the machine is stopped")));
}

#[test]
fn the_rule_for_forwards_is_on_until_the_device_owner_turns_it_off() {
    let bench = Bench::new("fwd-rule");
    let gate = || {
        let got = bench.ask("agent", "gate.get", json!({}));
        ok(&got)["gates"]["forward"].clone()
    };
    assert_eq!(gate(), true);
    // Rules that say nothing of it leave it on.
    let old = json!({"gates": {"rm": true, "network": true, "credential": true},
        "approval_timeout_s": 86400});
    ok(&bench.ask("user", "gate.set", old));
    assert_eq!(gate(), true);
    let mut off = json!({"gates": {"rm": true, "network": true, "credential": true,
        "forward": false}, "approval_timeout_s": 86400});
    let loosened = bench.ask("user", "gate.set", off.clone());
    assert_eq!(error_code(&loosened), "SYSEMBLE_INVALID_ARGUMENT");
    off["auth"] = json!("device_owner");
    ok(&bench.ask("user", "gate.set", off));
    assert_eq!(gate(), false);
    let answer = bench.ask(
        "agent",
        "env.forward",
        json!({"env": "dev", "action": "add", "guest_port": 80}),
    );
    let forward = &ok(&answer)["forward"];
    assert_eq!(forward["by"], "agent");
    drop(talk(forward["host_port"].as_u64().unwrap() as u16));
}

// ---- forwards into a peer target -------------------------------------------

fn sum(data: &[u8]) -> u32 {
    data.chunks(2)
        .map(|pair| u32::from(pair[0]) << 8 | u32::from(*pair.get(1).unwrap_or(&0)))
        .sum()
}

fn fold(mut sum: u32) -> [u8; 2] {
    while sum >> 16 != 0 {
        sum = (sum & 0xffff) + (sum >> 16);
    }
    (!(sum as u16)).to_be_bytes()
}

/// The guest behind a peer target's card, on `wire`: it answers address
/// resolution, takes connections to `port` and sends back what it gets, and
/// resets those to any other. No frame is lost here, so nothing is repeated.
fn play_guest(wire: UnixDatagram, port: u16, stop: Arc<AtomicBool>) {
    const MAC: [u8; 6] = [0x02, 0x33, 0, 0, 0, 2];
    const GATEWAY: [u8; 6] = [0x02, 0x33, 0, 0, 0, 1];
    const US: [u8; 4] = [192, 168, 127, 2];
    const THEM: [u8; 4] = [192, 168, 127, 1];
    let send = |segment: Vec<u8>| {
        let mut pseudo = [US, THEM].concat();
        pseudo.extend_from_slice(&[0, 6]);
        pseudo.extend_from_slice(&(segment.len() as u16).to_be_bytes());
        let mut segment = segment;
        let check = fold(sum(&pseudo) + sum(&segment));
        segment[16..18].copy_from_slice(&check);
        let mut ip = vec![0x45, 0];
        ip.extend_from_slice(&((20 + segment.len()) as u16).to_be_bytes());
        ip.extend_from_slice(&[0, 1, 0x40, 0, 64, 6, 0, 0]);
        ip.extend_from_slice(&US);
        ip.extend_from_slice(&THEM);
        let check = fold(sum(&ip));
        ip[10..12].copy_from_slice(&check);
        let frame = [&GATEWAY[..], &MAC, &[8, 0], &ip, &segment].concat();
        let _ = wire.send(&frame);
    };
    wire.set_read_timeout(Some(Duration::from_millis(50)))
        .unwrap();
    let mut buffer = vec![0u8; 65536];
    while !stop.load(Ordering::SeqCst) {
        let Ok(n) = wire.recv(&mut buffer) else {
            continue;
        };
        let frame = &buffer[..n];
        if frame[12..14] == [8, 6] {
            if frame[21] == 1 && frame[38..42] == US {
                let mut arp = [&GATEWAY[..], &MAC, &[8, 6, 0, 1, 8, 0, 6, 4, 0, 2]].concat();
                arp.extend([&MAC[..], &US, &GATEWAY, &THEM].concat());
                arp.resize(60, 0);
                let _ = wire.send(&arp);
            }
            continue;
        }
        let ip = &frame[14..];
        if frame[12..14] != [8, 0] || ip[9] != 6 {
            continue;
        }
        let total = usize::from(u16::from_be_bytes([ip[2], ip[3]]));
        let tcp = &ip[20..total];
        let word = |at: usize| u32::from_be_bytes(tcp[at..at + 4].try_into().unwrap());
        let (seq, ack, flags) = (word(4), word(8), tcp[13]);
        let data = &tcp[usize::from(tcp[12] >> 4) * 4..];
        let to = u16::from_be_bytes([tcp[2], tcp[3]]);
        let answer = |seq: u32, ack: u32, flags: u8, data: &[u8]| {
            let mut out = [&tcp[2..4], &tcp[0..2]].concat();
            out.extend_from_slice(&seq.to_be_bytes());
            out.extend_from_slice(&ack.to_be_bytes());
            out.extend_from_slice(&[0x50, flags, 0xff, 0xff, 0, 0, 0, 0]);
            out.extend_from_slice(data);
            send(out);
        };
        const FIN: u8 = 1;
        const SYN: u8 = 2;
        const RST: u8 = 4;
        const ACK: u8 = 16;
        if flags & RST != 0 {
            continue;
        }
        if flags & SYN != 0 {
            if to == port {
                answer(1000, seq.wrapping_add(1), SYN | ACK, &[]);
            } else {
                answer(0, seq.wrapping_add(1), RST | ACK, &[]);
            }
            continue;
        }
        let end = seq.wrapping_add(data.len() as u32);
        if !data.is_empty() {
            answer(ack, end, ACK, data);
        }
        if flags & FIN != 0 {
            let sent = ack.wrapping_add(data.len() as u32);
            answer(sent, end.wrapping_add(1), ACK | FIN, &[]);
        }
    }
}

#[test]
fn a_forward_into_a_peer_target_goes_through_its_forwarding_loop() {
    let bench = Bench::new("fwd-peer");
    bench.write("peer.yaml", PEER);
    ok(&bench.ask(
        "agent",
        "target.up",
        json!({"env": "dev", "file": "peer.yaml"}),
    ));
    let stop = Arc::new(AtomicBool::new(false));
    let guest = {
        let wire = bench.host.with(|state| state.wire.take()).unwrap();
        let stop = Arc::clone(&stop);
        std::thread::spawn(move || play_guest(wire, 80, stop))
    };
    // The agent's waits, like one into the workspace.
    let asked = json!({"env": "dev", "name": "main", "action": "add", "guest_port": 80});
    let job = bench.held(&bench.ask("agent", "target.forward", asked), "forward");
    let done = bench.approve(&job);
    assert_eq!(done["state"], "succeeded", "{done}");
    assert_eq!(done["result"]["forward"]["target"], "main");
    let first = done["result"]["forward"]["host_port"].as_u64().unwrap() as u16;
    drop(talk(first));
    drop(talk(first));
    assert!(
        bench.dialled.lock().unwrap().is_empty(),
        "not by the workspace's way"
    );
    // A port nobody in the guest listens on: the connection ends.
    let closed = bench.open(json!({"name": "main", "guest_port": 81}));
    let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, closed)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    assert!(matches!(stream.read(&mut [0u8; 1]), Ok(0) | Err(_)));

    let status = bench.client.call("target.status", json!({"env": "dev"}));
    assert_eq!(ok(&status)["forwards"].as_array().unwrap().len(), 2);
    let env = bench.client.call("env.status", json!({"env": "dev"}));
    assert!(
        ok(&env).get("forwards").is_none(),
        "not the workspace's own"
    );

    let into_workspace = bench.open(json!({"guest_port": 80}));
    ok(&bench.ask("agent", "target.down", json!({"env": "dev", "keep": true})));
    assert!(refused(first) && refused(closed));
    drop(talk(into_workspace));
    let rows = bench.rows();
    assert!(
        rows.contains(&(
            "system".to_string(),
            "target.forward".to_string(),
            format!("forward: closed main 127.0.0.1:{first} -> 80 (the machine is stopped)")
        )),
        "{rows:?}"
    );
    let answer = bench.ask(
        "user",
        "target.forward",
        json!({"env": "dev", "action": "add", "guest_port": 80}),
    );
    assert_eq!(error_code(&answer), "SYSEMBLE_TARGET_EXITED", "{answer}");
    stop.store(true, Ordering::SeqCst);
    guest.join().unwrap();

    // Started again, it has none; stopping the workspace closes them too.
    ok(&bench.ask("agent", "target.up", json!({"env": "dev"})));
    assert_eq!(bench.forwards().len(), 1);
    let again = bench.open(json!({"name": "main", "guest_port": 80}));
    ok(&bench.ask("user", "env.down", json!({"env": "dev"})));
    assert!(refused(again) && refused(into_workspace));
}

#[test]
fn targets_without_a_way_in_have_no_forwards() {
    let bench = Bench::new("fwd-never");
    bench.write("none.yaml", &format!("{PEER}network: none\n"));
    bench.write(
        "emulated.yaml",
        "apiVersion: sysemble.dev/target/v1\nimage: images/a.img\narch: x86_64\nmemory_mb: 512\n",
    );
    for (file, backend) in [("none.yaml", "peer"), ("emulated.yaml", "emulated")] {
        ok(&bench.ask("agent", "target.up", json!({"env": "dev", "file": file})));
        for actor in ["user", "agent"] {
            let answer = bench.ask(
                actor,
                "target.forward",
                json!({"env": "dev", "action": "add", "guest_port": 80}),
            );
            assert_eq!(error_code(&answer), "SYSEMBLE_INVALID_ARGUMENT", "{answer}");
            assert_eq!(
                answer["error"]["details"],
                json!({"backend": backend, "method": "target.forward",
                    "available": "never", "package": null})
            );
        }
        ok(&bench.ask("agent", "target.down", json!({"env": "dev"})));
    }
    let answer = bench.ask(
        "user",
        "target.forward",
        json!({"env": "dev", "name": "nobody", "action": "add", "guest_port": 80}),
    );
    assert_eq!(error_code(&answer), "SYSEMBLE_NOT_FOUND", "{answer}");
}

// ---- a target that reaches out ---------------------------------------------

/// Whether each start so far was given the card that reaches out, sound.
fn given(bench: &Bench) -> Vec<(bool, bool)> {
    bench.host.with(|state| {
        state
            .launched
            .iter()
            .map(|spec| (spec.devices.outbound.is_some(), spec.devices.sound))
            .collect()
    })
}

#[test]
fn a_target_that_reaches_out_waits_for_the_user_at_every_start() {
    let bench = Bench::new("out-agent");
    bench.write("out.yaml", &format!("{PEER}outbound: true\n"));
    let up = json!({"env": "dev", "file": "out.yaml"});
    // The workspaces' `network` gate is off by default; this one waits all
    // the same.
    let gates = bench.ask("agent", "gate.get", json!({}));
    assert_eq!(ok(&gates)["gates"]["network"], false);
    let job = bench.held(&bench.ask("agent", "target.up", up.clone()), "network");
    assert!(given(&bench).is_empty(), "nothing started");
    let listed = bench.ask("agent", "approval.list", json!({}));
    assert_eq!(
        ok(&listed)["approvals"][0]["summary"],
        "start target main of workspace dev with a network card that reaches out"
    );
    let done = bench.approve(&job);
    assert_eq!(done["state"], "succeeded", "{done}");
    assert_eq!(done["result"]["backend"], "peer", "{done}");
    assert_eq!(given(&bench), [(true, false)]);
    let status = bench.client.call("target.status", json!({"env": "dev"}));
    assert_eq!(ok(&status)["peer"]["outbound"], true, "{status}");
    assert_eq!(ok(&status)["peer"]["network"]["mode"], "ssh");

    // It runs: busy, and nobody is asked.
    let answer = bench.ask("agent", "target.up", json!({"env": "dev"}));
    assert_eq!(error_code(&answer), "SYSEMBLE_BUSY", "{answer}");
    // Every start is asked about, the same definition or not; the card's
    // address stays.
    ok(&bench.ask("agent", "target.down", json!({"env": "dev", "keep": true})));
    let again = bench.ask("agent", "target.up", json!({"env": "dev"}));
    let job = bench.held(&again, "network");
    assert_eq!(given(&bench).len(), 1);
    assert_eq!(bench.approve(&job)["state"], "succeeded");
    assert_eq!(given(&bench), [(true, false); 2]);
    let macs: Vec<String> = bench.host.with(|state| {
        state
            .launched
            .iter()
            .map(|spec| spec.devices.outbound.as_ref().unwrap().mac().to_string())
            .collect()
    });
    assert_eq!(macs[0], macs[1]);
    ok(&bench.ask("agent", "target.down", json!({"env": "dev"})));

    // Denied: not started, neither with the card nor without.
    let job = bench.held(&bench.ask("agent", "target.up", up), "network");
    ok(&bench.ask(
        "user",
        "approval.decide",
        json!({"job": job, "decision": "deny"}),
    ));
    assert_eq!(given(&bench).len(), 2);
}

#[test]
fn the_yes_is_to_the_definition_that_was_asked_about() {
    let bench = Bench::new("out-swap");
    bench.write("out.yaml", &format!("{PEER}outbound: true\n"));
    let up = json!({"env": "dev", "file": "out.yaml"});
    let job = bench.held(&bench.ask("agent", "target.up", up.clone()), "network");
    bench.write("out.yaml", &format!("{PEER}outbound: true\ncpus: 4\n"));
    // Another file, another request.
    let other = bench.held(&bench.ask("agent", "target.up", up), "network");
    assert_ne!(other, job);
    let done = bench.approve(&job);
    assert_eq!(done["state"], "failed", "{done}");
    assert_eq!(done["error"]["code"], "SYSEMBLE_INVALID_ARGUMENT");
    assert!(given(&bench).is_empty());
    assert_eq!(bench.approve(&other)["state"], "succeeded");
    assert_eq!(given(&bench), [(true, false)]);
}

#[test]
fn without_a_yes_the_runtime_itself_does_not_start_it() {
    let bench = Bench::new("out-inner");
    bench.write("out.yaml", &format!("{PEER}outbound: true\n"));
    // Past the gate: what a definition swapped after the gate's look would
    // come to.
    let error = bench
        .supervisor()
        .target_up(
            &serde_json::from_value(json!({"env": "dev", "file": "out.yaml"})).unwrap(),
            "s-test",
        )
        .unwrap_err();
    assert_eq!(error.code.as_str(), "SYSEMBLE_APPROVAL_REQUIRED");
    assert!(given(&bench).is_empty());
}

/// Nobody is asked to approve what then could not start.
#[test]
fn where_a_target_has_no_sound_nobody_is_asked_and_nothing_starts() {
    let bench = Bench::with("out-no-sound", |config| config.target_sound = false);
    for more in ["", "outbound: true\n"] {
        bench.write("out.yaml", &format!("{PEER}{more}sound: true\n"));
        for by in ["agent", "user"] {
            let said = bench.ask(by, "target.up", json!({"env": "dev", "file": "out.yaml"}));
            assert_eq!(error_code(&said), "SYSEMBLE_HOST_UNSUPPORTED", "{said}");
            assert!(error_message(&said).starts_with("sound: "), "{said}");
        }
    }
    let listed = bench.ask("agent", "approval.list", json!({}));
    assert_eq!(ok(&listed)["approvals"], json!([]));
    assert!(given(&bench).is_empty());
    // The card alone is another matter.
    bench.write("out.yaml", &format!("{PEER}outbound: true\n"));
    let up = json!({"env": "dev", "file": "out.yaml"});
    ok(&bench.ask("user", "target.up", up));
    assert_eq!(given(&bench), [(true, false)]);
}

#[test]
fn the_user_starts_it_at_once_and_a_plain_target_never_gets_the_card() {
    let bench = Bench::new("out-user");
    bench.write("out.yaml", &format!("{PEER}outbound: true\nsound: true\n"));
    bench.write("plain.yaml", PEER);
    ok(&bench.ask(
        "user",
        "target.up",
        json!({"env": "dev", "file": "out.yaml"}),
    ));
    ok(&bench.ask(
        "user",
        "target.up",
        json!({"env": "dev", "file": "plain.yaml", "name": "plain"}),
    ));
    assert_eq!(given(&bench), [(true, true), (false, false)]);
    let status = |name: &str| {
        let status = bench
            .client
            .call("target.status", json!({"env": "dev", "name": name}));
        ok(&status)["peer"].clone()
    };
    assert_eq!(status("main")["sound"], true);
    assert_eq!(status("main")["outbound"], true);
    assert!(status("plain").get("sound").is_none());
    assert!(status("plain").get("outbound").is_none());

    for (text, field) in [
        (
            format!("{PEER}outbound: true\nnetwork: none\n"),
            "outbound:",
        ),
        (
            "apiVersion: sysemble.dev/target/v1\nimage: images/a.img\narch: x86_64\noutbound: true\n"
                .to_string(),
            "outbound:",
        ),
        (
            "apiVersion: sysemble.dev/target/v1\nimage: images/a.img\narch: x86_64\nsound: true\n"
                .to_string(),
            "sound:",
        ),
    ] {
        bench.write("bad.yaml", &text);
        for actor in ["user", "agent"] {
            let answer = bench.ask(
                actor,
                "target.up",
                json!({"env": "dev", "file": "bad.yaml", "name": "bad"}),
            );
            assert_eq!(error_code(&answer), "SYSEMBLE_INVALID_ARGUMENT", "{answer}");
            assert!(error_message(&answer).contains(field), "{answer}");
        }
    }
}

/// The hard rule: the same definition gives a self-test's machine no way out
/// and no sound, and a verdict's no card at all; nobody is asked.
#[test]
fn a_self_tests_and_a_verdicts_machine_get_none_of_it() {
    let bench = Bench::new("out-verdict");
    bench
        .host
        .with(|state| state.serial_on_start = b"host login: \n".to_vec());
    bench.write("out.yaml", &format!("{PEER}outbound: true\nsound: true\n"));
    bench.write(
        "check.yaml",
        "apiVersion: sysemble.dev/check/v1\ntarget: out.yaml\nsteps:\n  - boot: {}\n  - assert: {serial: \"host login:\"}\n",
    );
    let run = |method: &str| {
        let started = bench.ask("agent", method, json!({"env": "dev", "file": "check.yaml"}));
        let job = ok(&started)["job"].as_str().unwrap().to_string();
        let done = bench.client.wait_job(&job, 60)["result"].clone();
        assert_eq!(done["state"], "succeeded", "{method}: {done}");
        assert_eq!(done["result"]["verdict"], "pass", "{method}: {done}");
    };
    run("check.run");
    assert_eq!(given(&bench), [(false, false)]);
    // While a verdict's machine runs there is no forward to be had of it: it
    // has no name to ask by. Afterwards none was opened.
    run("verify.run");
    assert_eq!(given(&bench), [(false, false); 2]);
    let cards: Vec<bool> = bench
        .host
        .with(|state| state.launched.iter().map(|spec| spec.network).collect());
    assert_eq!(cards, [true, false], "the verdict's has no card at all");
    assert!(bench.forwards().is_empty());
}

// ---- sound -----------------------------------------------------------------

fn helper_args(home: &Path) -> String {
    fs::read_to_string(home.join("workspaces/dev/helper-args.txt")).unwrap_or_default()
}

#[test]
fn a_workspace_has_sound_only_when_asked_and_only_with_a_display() {
    let bench = Bench::new("sound-env");
    let home = bench.fixture.home.path();
    let status = || ok(&bench.client.call("env.status", json!({"env": "dev"}))).clone();
    assert!(!helper_args(home).contains("--sound"));
    assert!(status().get("sound").is_none());
    let down = || {
        ok(&bench.ask("agent", "env.down", json!({"env": "dev"})));
    };
    let up = |extra: Value| {
        let waited = bench.client.up("dev", &bench.fixture.repo, extra);
        assert_eq!(waited["result"]["state"], "succeeded", "{waited}");
    };
    down();
    let mut mute =
        json!({"name": "dev", "repo": bench.fixture.repo.display().to_string(), "sound": true});
    let answer = bench.ask("agent", "env.up", mute.clone());
    assert_eq!(error_code(&answer), "SYSEMBLE_INVALID_ARGUMENT", "{answer}");
    up(json!({"display": true, "sound": true}));
    assert!(
        helper_args(home).contains("--sound"),
        "{}",
        helper_args(home)
    );
    assert_eq!(status()["sound"], true);
    // A running one is not changed.
    mute["sound"] = json!(false);
    let answer = bench.ask("agent", "env.up", mute);
    assert!(
        error_message(&answer).contains("sound on -> off"),
        "{answer}"
    );
    // Kept from one start to the next, and gone with the display.
    down();
    up(json!({}));
    assert!(helper_args(home).contains("--sound"));
    down();
    up(json!({"display": false}));
    assert!(!helper_args(home).contains("--sound"));
}
