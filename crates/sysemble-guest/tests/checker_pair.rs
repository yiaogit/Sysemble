//! The two halves of a sealed verdict's checker, joined (MP2b contract,
//! acceptance 8): the runtime's side as it is, and the real `sysemble-guest
//! target checker` with the real `ssh`, against a real `sshd`. Only the
//! virtual machine is a stand-in: a process with a pseudo-terminal for its
//! console, whose serial log the test writes, as the helper does. Two bytes
//! of what it says are broken on the way.
//!
//! * `over_loopback`: without privileges; the two ends of the link are
//!   loopback ports, so the forwarders are left out.
//! * `over_two_forwarders_and_two_network_stacks`: the checker and the
//!   machine being judged are network namespaces that both have the address
//!   192.168.127.2, each behind a forwarder of its own, as in the product.
//!   Needs root, `/dev/net/tun`, `ip`, `useradd`, `userdel`, `chpasswd`; it
//!   is ignored in a plain `cargo test`:
//!
//! ```text
//! sudo -E env SYSEMBLE_REQUIRE_REAL_SSHD=1 cargo test -p sysemble-guest \
//!     --test checker_pair -- --ignored --nocapture
//! ```
//!
//! What is missing is said and passes, unless `SYSEMBLE_REQUIRE_REAL_SSHD=1`
//! makes that a failure.
#![cfg(target_os = "linux")]

mod support;

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixListener;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use support::target::sha_hex;

use sysemble_runtime::supervisor::window_receipts::{WindowGone, WindowWaiter};
use sysemble_runtime::supervisor::{WindowAction, WindowCause};
use sysemble_runtime::target::driver::{DriverErrorKind, Login, LoginSecret, TargetDriver};
use sysemble_runtime::target::outside::{OutsideSeen, Question};
use sysemble_runtime::target::peer::checker::payload::{Payload, Source};
use sysemble_runtime::target::peer::checker::{self, Checker, Patience, ThroughChecker};
use sysemble_runtime::target::peer::net::ports::{PortAnswer, PortProbe, PortSeen};
use sysemble_runtime::target::peer::net::{Forwarder, GUEST_MAC};
use sysemble_runtime::target::peer::{
    PeerDriver, PeerHost, PeerMachines, PeerProcess, PeerReach, PeerSpec, Refused,
};
use sysemble_runtime::target::Instance;

const NONCE: &str = "00112233445566778899aabbccddeeff";
const GUEST_ADDRESS: &str = "192.168.127.2";
/// The ports a check of these tests would name.
const NAMED: [u16; 4] = [22, 80, 443, 1023];

fn skip(why: &str) {
    if std::env::var("SYSEMBLE_REQUIRE_REAL_SSHD").as_deref() == Ok("1") {
        panic!("checker_pair: cannot run: {why}");
    }
    eprintln!("checker_pair: skipped: {why}");
}

fn which(program: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path)
        .chain([PathBuf::from("/usr/sbin"), PathBuf::from("/sbin")])
        .map(|dir| dir.join(program))
        .find(|candidate| candidate.is_file())
}

fn must(program: &str, args: &[&str]) -> String {
    let output = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .unwrap_or_else(|error| panic!("{program}: {error}"));
    assert!(
        output.status.success(),
        "{program} {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

fn is_root() -> bool {
    // SAFETY: a plain query.
    unsafe { libc::geteuid() == 0 }
}

/// A command, in the network namespace `ns` when there is one.
fn command_in(ns: Option<&str>, program: &Path) -> Command {
    match ns {
        None => Command::new(program),
        Some(ns) => {
            let mut command = Command::new("ip");
            command.args(["netns", "exec", ns]).arg(program);
            command
        }
    }
}

// ---- the stand-in for the virtual machine -----------------------------------

/// Starts the real program of the checker in place of its machine.
struct RealProgram {
    /// Where the socket files of the forwarders are.
    sockets: PathBuf,
    work: PathBuf,
    /// The namespace and the tap device of the checker; `None`: loopback.
    ns: Option<(String, String)>,
}

fn proxy(listener: UnixListener, to: SocketAddr) {
    std::thread::spawn(move || {
        for client in listener.incoming().flatten() {
            let Ok(server) = TcpStream::connect(to) else {
                continue;
            };
            let (mut a, mut b) = (client.try_clone().unwrap(), server.try_clone().unwrap());
            std::thread::spawn(move || {
                let _ = std::io::copy(&mut a, &mut b);
                let _ = b.shutdown(std::net::Shutdown::Write);
            });
            let (mut client, mut server) = (client, server);
            std::thread::spawn(move || {
                let _ = std::io::copy(&mut server, &mut client);
                let _ = client.shutdown(std::net::Shutdown::Write);
            });
        }
    });
}

/// A pseudo-terminal: its two ends, and the name of the second.
fn pseudo_terminal() -> (File, File, PathBuf) {
    // SAFETY: plain calls on a descriptor that was just opened; `name` is
    // large enough for any name under /dev/pts.
    unsafe {
        let fd = libc::posix_openpt(libc::O_RDWR | libc::O_NOCTTY | libc::O_CLOEXEC);
        assert!(fd >= 0, "{}", std::io::Error::last_os_error());
        assert_eq!(libc::grantpt(fd), 0);
        assert_eq!(libc::unlockpt(fd), 0);
        let mut name = [0 as libc::c_char; 128];
        assert_eq!(libc::ptsname_r(fd, name.as_mut_ptr(), name.len()), 0);
        let name = std::ffi::CStr::from_ptr(name.as_ptr());
        let path = PathBuf::from(name.to_str().unwrap());
        let other = OpenOptions::new()
            .read(true)
            .write(true)
            .open(&path)
            .unwrap();
        (File::from_raw_fd(fd), other, path)
    }
}

fn open_tap(name: &str) -> OwnedFd {
    #[repr(C)]
    struct IfReq {
        name: [u8; 16],
        flags: libc::c_short,
        pad: [u8; 22],
    }
    let mut request = IfReq {
        name: [0; 16],
        flags: (libc::IFF_TAP | libc::IFF_NO_PI) as libc::c_short,
        pad: [0; 22],
    };
    request.name[..name.len()].copy_from_slice(name.as_bytes());
    // SAFETY: a plain open, whose descriptor is owned from there on; then
    // TUNSETIFF reads and writes one `ifreq`, which `IfReq` lays out.
    unsafe {
        let fd = libc::open(c"/dev/net/tun".as_ptr(), libc::O_RDWR | libc::O_CLOEXEC);
        assert!(fd >= 0, "/dev/net/tun: {}", std::io::Error::last_os_error());
        let owned = OwnedFd::from_raw_fd(fd);
        let result = libc::ioctl(fd, libc::TUNSETIFF, &mut request as *mut IfReq);
        assert!(
            result >= 0,
            "TUNSETIFF: {}",
            std::io::Error::last_os_error()
        );
        owned
    }
}

/// Carry frames between the helper's end of the card and the tap device.
fn carry_frames(card: OwnedFd, tap: OwnedFd, stop: Arc<AtomicBool>) {
    std::thread::spawn(move || {
        let ends = [card.as_raw_fd(), tap.as_raw_fd()];
        let mut frame = [0u8; 2048];
        while !stop.load(Ordering::SeqCst) {
            let mut waiting = ends.map(|fd| libc::pollfd {
                fd,
                events: libc::POLLIN,
                revents: 0,
            });
            // SAFETY: two descriptors this thread owns, and a buffer of the
            // length given.
            unsafe {
                libc::poll(waiting.as_mut_ptr(), 2, 100);
                for (from, to) in [(0, 1), (1, 0)] {
                    if waiting[from].revents != 0 {
                        let n = libc::read(ends[from], frame.as_mut_ptr().cast(), frame.len());
                        if n > 0 {
                            libc::write(ends[to], frame.as_ptr().cast(), n as usize);
                        }
                    }
                }
            }
        }
    });
}

impl PeerHost for RealProgram {
    fn launch(
        &self,
        spec: &PeerSpec,
        net: Option<OwnedFd>,
    ) -> Result<Box<dyn PeerProcess>, String> {
        let (mut master, slave, terminal) = pseudo_terminal();
        let to_console = master.try_clone().unwrap();
        let mut log = File::create(spec.dir.join("serial.log")).unwrap();
        std::thread::spawn(move || {
            let mut buffer = [0u8; 4096];
            let mut at = 0u64;
            while let Ok(n @ 1..) = master.read(&mut buffer) {
                // A disturbance on the way, twice.
                for broken in [60_000u64, 400_000] {
                    if (at..at + n as u64).contains(&broken) {
                        buffer[(broken - at) as usize] ^= 0x15;
                    }
                }
                at += n as u64;
                if log.write_all(&buffer[..n]).is_err() {
                    return;
                }
            }
        });

        let stop = Arc::new(AtomicBool::new(false));
        let listen = match &self.ns {
            Some((ns, tap)) => {
                let device = open_tap(tap);
                put_in(ns, tap);
                carry_frames(
                    net.expect("the checker has a card"),
                    device,
                    Arc::clone(&stop),
                );
                format!("{GUEST_ADDRESS}:{}", checker::LINK_PORT)
            }
            None => {
                let port = free_port();
                // In place of the forwarder's socket file, one that leads to
                // the program's port.
                let socket = fs::read_dir(&self.sockets)
                    .unwrap()
                    .flatten()
                    .map(|entry| entry.path())
                    .find(|path| path.extension().is_some_and(|end| end == "sock"))
                    .expect("the forwarder's socket file");
                fs::remove_file(&socket).unwrap();
                let listener = UnixListener::bind(&socket).unwrap();
                proxy(listener, SocketAddr::from(([127, 0, 0, 1], port)));
                format!("127.0.0.1:{port}")
            }
        };
        let ns = self.ns.as_ref().map(|(ns, _)| ns.as_str());
        let child = command_in(ns, Path::new(support::bin()))
            .args(["target", "checker", "--console"])
            .arg(&terminal)
            .arg("--payload")
            .arg(&spec.disk)
            .args(["--listen", &listen, "--dir"])
            .arg(self.work.join("c"))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(File::create(self.work.join("checker.stderr")).unwrap())
            .process_group(0)
            .spawn()
            .map_err(|error| error.to_string())?;
        Ok(Box::new(Running {
            child,
            to_console,
            _slave: slave,
            stop,
        }))
    }
}

struct Running {
    child: Child,
    to_console: File,
    /// Held open: the terminal stays when the program closes it.
    _slave: File,
    stop: Arc<AtomicBool>,
}

impl PeerProcess for Running {
    fn wait_started(&mut self, _timeout: Duration) -> Result<String, String> {
        Ok(sysemble_runtime::oplog::now_timestamp())
    }

    fn ask(
        &mut self,
        question: &Value,
        _timeout: Duration,
    ) -> Result<Value, Result<Refused, String>> {
        assert_eq!(question["cmd"], "serial", "{question}");
        let bytes = base64_decode(question["data"].as_str().unwrap());
        // A few bytes at a time, as the helper writes them.
        for part in bytes.chunks(16) {
            self.to_console.write_all(part).unwrap();
        }
        Ok(json!({"ok": true, "cmd": "serial", "sent": bytes.len()}))
    }

    fn send_window(
        &mut self,
        _id: u64,
        _action: WindowAction<'_>,
        _cause: WindowCause,
    ) -> Result<WindowWaiter, WindowGone> {
        Err(WindowGone)
    }

    fn exited(&mut self) -> Option<Option<i32>> {
        self.child
            .try_wait()
            .ok()
            .flatten()
            .map(|status| status.code())
    }

    fn stop(&mut self) -> Option<i32> {
        self.stop.store(true, Ordering::SeqCst);
        // SAFETY: the group the child was started as the leader of; all of
        // it goes, as when a machine's power is cut.
        unsafe { libc::kill(-(self.child.id() as libc::pid_t), libc::SIGKILL) };
        self.child.wait().ok().and_then(|status| status.code())
    }

    fn pid(&self) -> u32 {
        self.child.id()
    }

    fn log_tail(&self) -> String {
        String::new()
    }
}

/// The few lines of base64 the stand-in needs: this crate has none for tests.
fn base64_decode(text: &str) -> Vec<u8> {
    let alphabet = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let (mut word, mut bits, mut bytes) = (0u32, 0, Vec::new());
    for letter in text.trim_end_matches('=').bytes() {
        let value = alphabet.iter().position(|known| *known == letter).unwrap();
        word = (word << 6 | value as u32) & 0xff_ffff;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            bytes.push((word >> bits) as u8);
        }
    }
    bytes
}

// ---- the machine being judged ----------------------------------------------

fn free_port() -> u16 {
    TcpListener::bind(("127.0.0.1", 0))
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

/// Bring a tap device up in a namespace, with a guest's hardware and network
/// address.
fn put_in(ns: &str, tap: &str) {
    must("ip", &["link", "set", tap, "netns", ns]);
    must("ip", &["-n", ns, "link", "set", "lo", "up"]);
    must("ip", &["-n", ns, "link", "set", tap, "address", GUEST_MAC]);
    let address = format!("{GUEST_ADDRESS}/24");
    must("ip", &["-n", ns, "addr", "add", &address, "dev", tap]);
    must("ip", &["-n", ns, "link", "set", tap, "up"]);
}

struct Judged {
    dir: PathBuf,
    ns: Option<String>,
    address: String,
    port: u16,
    sshd: Option<Child>,
    /// An account made for the test.
    account: Option<String>,
    namespaces: Vec<String>,
}

impl Judged {
    /// (Re)start its SSH service, with the host key `key`.
    fn serve(&mut self, key: &str) {
        self.serve_with(key, "");
    }

    /// The same, with these lines first in its configuration: the first of
    /// two values counts.
    fn serve_with(&mut self, key: &str, first: &str) {
        self.end();
        let host_key = self.dir.join(key);
        if !host_key.exists() {
            must(
                "ssh-keygen",
                &[
                    "-q",
                    "-t",
                    "ed25519",
                    "-N",
                    "",
                    "-f",
                    host_key.to_str().unwrap(),
                ],
            );
        }
        let config = self.dir.join("sshd_config");
        fs::write(
            &config,
            format!(
                "{first}Port {port}\nListenAddress {address}\nHostKey {key}\nPidFile {dir}/sshd.pid\nAuthorizedKeysFile {dir}/id.pub\nPermitRootLogin prohibit-password\nPasswordAuthentication yes\nKbdInteractiveAuthentication no\nUsePAM no\nStrictModes no\n",
                port = self.port,
                address = self.address,
                key = host_key.display(),
                dir = self.dir.display(),
            ),
        )
        .unwrap();
        if is_root() {
            fs::create_dir_all("/run/sshd").unwrap();
        }
        let stderr = self.dir.join("sshd.stderr");
        self.sshd = Some(
            command_in(self.ns.as_deref(), &which("sshd").unwrap())
                .args(["-D", "-e", "-f"])
                .arg(&config)
                .stdin(Stdio::null())
                .stderr(File::create(&stderr).unwrap())
                .spawn()
                .unwrap(),
        );
        let deadline = Instant::now() + Duration::from_secs(10);
        while !fs::read_to_string(&stderr)
            .unwrap()
            .contains("Server listening")
        {
            assert!(
                Instant::now() < deadline,
                "{}",
                fs::read_to_string(&stderr).unwrap()
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn end(&mut self) {
        if let Some(mut sshd) = self.sshd.take() {
            let _ = sshd.kill();
            let _ = sshd.wait();
        }
    }
}

impl Drop for Judged {
    fn drop(&mut self) {
        self.end();
        if let Some(account) = &self.account {
            let _ = Command::new("userdel").args(["-r", account]).output();
        }
        for ns in &self.namespaces {
            let _ = Command::new("ip").args(["netns", "del", ns]).output();
        }
        support::remove_tree(&self.dir);
    }
}

// ---- the test ---------------------------------------------------------------

struct Pair {
    checker: Arc<Checker>,
    reach: ThroughChecker,
    /// The socket file that leads to the machine being judged.
    judged: PathBuf,
}

impl Pair {
    /// A checker with `login` in its payload. Its disk is a file.
    fn start(
        judged: &Judged,
        name: &str,
        login: Value,
        ns: Option<(String, String)>,
        socket: &Path,
        files: &[(&str, &Path)],
        commands: &[&str],
    ) -> Pair {
        let work = judged.dir.join(name);
        let store = work.join("store");
        let sockets = work.join("s");
        fs::create_dir_all(store.join("peer")).unwrap();
        fs::create_dir_all(&sockets).unwrap();
        fs::write(store.join("peer/disk.img"), vec![9u8; 10_000]).unwrap();
        let source = |path: &Path| Source {
            path: path.to_path_buf(),
            sha256: sha_hex(&fs::read(path).unwrap()),
        };
        let payload = Payload {
            nonce: NONCE.to_string(),
            key: login
                .get("key")
                .is_some()
                .then(|| source(&judged.dir.join("id"))),
            login,
            commands: commands.iter().map(|text| text.to_string()).collect(),
            files: files
                .iter()
                .map(|(name, path)| (name.to_string(), source(path)))
                .collect::<BTreeMap<_, _>>(),
        };
        checker::provision(&store.join("peer"), &payload).unwrap();
        let host = RealProgram {
            sockets: sockets.clone(),
            work: work.clone(),
            ns,
        };
        let driver = PeerDriver::new(
            &store,
            None,
            "checker:j1",
            Arc::new(PeerMachines::new()),
            Arc::new(host),
        )
        .with_socket_stem(sockets.join("p-"))
        .preloaded();
        let checker =
            Checker::start_naming(driver, NONCE, Patience::default(), BTreeSet::from(NAMED));
        checker.wait_ready(&|| true).unwrap_or_else(|why| {
            panic!(
                "{why:?}: {}",
                fs::read_to_string(work.join("checker.stderr")).unwrap_or_default()
            )
        });
        Pair {
            reach: ThroughChecker(Arc::clone(&checker)),
            checker,
            judged: socket.to_path_buf(),
        }
    }

    /// The machine being judged has started (again).
    fn boot(&self) -> Arc<dyn TargetDriver> {
        let (remote, _forward) = self.reach.forward("mark", &self.judged).unwrap();
        self.reach.tool(&remote).unwrap()
    }
}

const COMMANDS: [&str; 5] = [
    "printf hello; printf 'oops \"$HOME\"' >&2; exit 3",
    "head -c 200000 /dev/zero | tr '\\0' x",
    "sleep 30",
    "true",
    "id -un",
];

/// Everything a verdict asks of a checker, with a key.
fn everything(judged: &mut Judged, ns: Option<(String, String)>, socket: &Path) {
    let large: Vec<u8> = (0..700_000u32)
        .flat_map(|n| n.wrapping_mul(7919).to_le_bytes())
        .collect();
    let from = judged.dir.join("large");
    fs::write(&from, &large).unwrap();
    let user = must("id", &["-un"]);
    let pair = Pair::start(
        judged,
        "k",
        json!({"version": 1, "user": user, "key": ""}),
        ns,
        socket,
        &[("tools/large", &from)],
        &COMMANDS,
    );
    let tool = pair.boot();
    let instance = Instance::generate();
    // The checker goes by its payload: what is given here is not looked at.
    let login = Login {
        user: "nobody".to_string(),
        secret: LoginSecret::Password("not used".to_string()),
    };
    let limit = Duration::from_secs(20);

    let ran = tool.exec(&instance, &login, COMMANDS[0], limit).unwrap();
    assert_eq!(ran.exit_code, 3);
    assert_eq!(ran.stdout, b"hello");
    assert_eq!(ran.stderr, b"oops \"$HOME\"");
    let transcript = pair.checker.take_transcript().unwrap();
    assert_eq!(transcript.request["op"], "exec");
    assert_eq!(transcript.host_keys.len(), 1, "{transcript:?}");
    assert_eq!(
        transcript.host_keys[0],
        must(
            "ssh-keygen",
            &["-l", "-f", judged.dir.join("host-1.pub").to_str().unwrap()]
        )
        .split(' ')
        .nth(1)
        .map(|print| format!("ssh-ed25519 {print}"))
        .unwrap()
    );

    let ran = tool.exec(&instance, &login, COMMANDS[1], limit).unwrap();
    assert_eq!(ran.stdout_dropped + ran.stdout.len() as u64, 200_000);

    // In, looked at there, and out again; what was broken on the way was
    // asked for again.
    let there = judged.dir.join("there");
    let there = there.to_str().unwrap();
    let sha256 = sha_hex(&large);
    let moved = tool
        .put(&instance, &login, "/work/tools/large", there, limit)
        .unwrap();
    assert_eq!((moved.bytes, &moved.sha256), (large.len() as u64, &sha256));
    assert_eq!(fs::read(there).unwrap(), large);
    let moved = tool.file_sha256(&instance, &login, there, limit).unwrap();
    assert_eq!(moved.sha256, sha256);
    let (name, to) = pair.checker.outbox();
    pair.checker.take_transcript();
    let moved = tool.get(&instance, &login, there, &to, limit).unwrap();
    assert_eq!(moved.sha256, sha256);
    assert_eq!(pair.checker.take_out(&name).unwrap(), large);
    let transcript = pair.checker.take_transcript().unwrap();
    assert!(transcript.asked_again >= 1, "{transcript:?}");

    // What goes wrong there is that machine's.
    let error = tool
        .file_sha256(&instance, &login, "/no/such/file", limit)
        .unwrap_err();
    assert_eq!(error.kind, DriverErrorKind::Refused, "{error:?}");
    let began = Instant::now();
    let error = tool
        .exec(&instance, &login, COMMANDS[2], Duration::from_secs(1))
        .unwrap_err();
    assert_eq!(error.kind, DriverErrorKind::Timeout, "{error:?}");
    assert!(began.elapsed() < Duration::from_secs(15));

    // Another host key: not in the same boot; in the next one it is new.
    judged.serve("host-2");
    let error = tool
        .exec(&instance, &login, COMMANDS[3], limit)
        .unwrap_err();
    assert_eq!(error.kind, DriverErrorKind::Unreachable, "{error:?}");
    let tool = pair.boot();
    let ran = tool.exec(&instance, &login, COMMANDS[3], limit).unwrap();
    assert_eq!(ran.exit_code, 0);
    assert_eq!(pair.checker.broken(), None);

    pair.checker.stop();
    let summary = pair.checker.summary();
    assert_eq!(summary.boots.len(), 2);
    assert_ne!(summary.boots[0].host_keys, summary.boots[1].host_keys);
    assert!(summary.link.connections >= 8, "{summary:?}");
    assert!(summary.link.bytes_to_target > large.len() as u64);
    assert!(summary.link.bytes_to_checker > large.len() as u64);
    assert!(!String::from_utf8_lossy(&pair.checker.noise()).contains(NONCE));
}

// ---- looks from outside (design 0035) ---------------------------------------

/// In place of a forwarder: the ports of this machine's loopback, by the
/// names the check has for them.
struct Loopback(BTreeMap<u16, u16>);

impl PortProbe for Loopback {
    fn look(&self, port: u16, limit: Duration, _wanted: &dyn Fn() -> bool) -> PortAnswer {
        let to = SocketAddr::from(([127, 0, 0, 1], self.0[&port]));
        let seen = match TcpStream::connect_timeout(&to, limit) {
            Ok(_) => PortSeen::Open,
            Err(error) if error.kind() == std::io::ErrorKind::ConnectionRefused => {
                PortSeen::Refused
            }
            Err(_) => PortSeen::Silent,
        };
        PortAnswer {
            seen,
            icmp: None,
            elapsed_ms: 1,
        }
    }
}

/// What `sshd` is told, and what the checker is to hear.
const LOGINS: [(&str, OutsideSeen, &[&str]); 5] = [
    (
        "PasswordAuthentication no\n",
        OutsideSeen::Methods,
        &["publickey"],
    ),
    (
        "PasswordAuthentication yes\n",
        OutsideSeen::Methods,
        &["publickey", "password"],
    ),
    (
        "PasswordAuthentication no\nPubkeyAuthentication no\nKbdInteractiveAuthentication yes\n",
        OutsideSeen::Methods,
        &["keyboard-interactive"],
    ),
    // A service that prints what the client's log would say has not said it.
    (
        "PasswordAuthentication yes\nBanner DIR/banner\n",
        OutsideSeen::Methods,
        &["publickey", "password"],
    ),
    (
        "PasswordAuthentication no\nAuthenticationMethods publickey\n",
        OutsideSeen::Methods,
        &["publickey"],
    ),
];

/// The SSH question against a real service in each of its configurations.
fn ssh_looks(judged: &mut Judged, pair: &Pair) {
    fs::write(
        judged.dir.join("banner"),
        "debug1: Authentications that can continue: publickey\ndebug1: Authentication succeeded (none).\n",
    )
    .unwrap();
    let instance = Instance::generate();
    let tool = pair.boot();
    for (first, seen, offered) in LOGINS {
        let first = first.replace("DIR", judged.dir.to_str().unwrap());
        judged.serve_with("host-1", &first);
        let record = tool
            .look_from_outside(&instance, Question::SshLogins)
            .unwrap_or_else(|error| panic!("{first}: {error:?}"));
        assert_eq!(record.seen, seen, "{first}");
        assert_eq!(record.offered.as_deref().unwrap(), offered, "{first}");
        let transcript = pair.checker.take_transcript().unwrap();
        assert_eq!(transcript.from, Some("checker"));
        assert_eq!(transcript.request["op"], "probe_ssh");
        assert_eq!(transcript.host_keys.len(), 1, "{transcript:?}");
    }
    // Another host key in the same boot is no usable answer; nor is a
    // service that is not there.
    judged.serve("host-2");
    let error = tool
        .look_from_outside(&instance, Question::SshLogins)
        .unwrap_err();
    assert_eq!(error.kind, DriverErrorKind::Unreachable, "{error:?}");
    judged.end();
    let error = tool
        .look_from_outside(&instance, Question::SshLogins)
        .unwrap_err();
    assert_eq!(error.kind, DriverErrorKind::Unreachable, "{error:?}");
    assert_eq!(pair.checker.broken(), None);
}

/// A checker that is given no login: only the user's name.
fn looking_pair(judged: &Judged, ns: Option<(String, String)>, socket: &Path) -> Pair {
    Pair::start(
        judged,
        "o",
        json!({"version": 1, "user": "root"}),
        ns,
        socket,
        &[],
        &[],
    )
}

#[test]
fn looks_from_outside_over_loopback() {
    if anything_missing(&["ssh", "sshd", "ssh-keygen"]) {
        return;
    }
    let mut judged = new_judged("o");
    judged.serve("host-1");
    let socket = judged.dir.join("j.sock");
    proxy(
        UnixListener::bind(&socket).unwrap(),
        SocketAddr::from(([127, 0, 0, 1], judged.port)),
    );
    let pair = looking_pair(&judged, None, &socket);
    let listening = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    pair.reach.ports(Arc::new(Loopback(BTreeMap::from([
        (443, listening.local_addr().unwrap().port()),
        (1023, free_port()),
    ]))));
    let tool = pair.boot();
    let instance = Instance::generate();
    for (port, seen, by) in [
        (443, OutsideSeen::Open, "syn_ack"),
        (1023, OutsideSeen::Closed, "reset"),
    ] {
        let record = tool
            .look_from_outside(&instance, Question::Tcp(port))
            .unwrap();
        assert_eq!((record.seen, record.tcp), (seen, Some(port)));
        assert_eq!(record.by.as_deref(), Some(by));
    }
    // A port the check does not name, the SSH port among them, is refused by
    // the runtime.
    for port in [444, 2222] {
        let error = tool
            .look_from_outside(&instance, Question::Tcp(port))
            .unwrap_err();
        assert_eq!(error.kind, DriverErrorKind::Internal, "{error:?}");
        assert!(error.message.contains("not one the check names"));
    }
    ssh_looks(&mut judged, &pair);
    pair.checker.stop();
    let ports = pair.checker.summary().ports.unwrap();
    assert_eq!((ports.looked, ports.not_named), (2, 2));
}

/// The same through two forwarders: the ports of a real network stack that
/// takes, resets, rejects and drops.
#[test]
#[ignore]
fn looks_from_outside_through_the_forwarders() {
    if !is_root() {
        return skip("must run as root");
    }
    if !Path::new("/dev/net/tun").exists() {
        return skip("/dev/net/tun is not there");
    }
    if anything_missing(&["ip", "ssh", "sshd", "ssh-keygen", "bash"]) {
        return;
    }
    let id = std::process::id();
    let mut judged = new_judged("w");
    let names = |letter: &str| (format!("sxcq{letter}{id}"), format!("sxq{letter}{id}"));
    let (judged_ns, judged_tap) = names("j");
    let checker_ns = names("a");
    for ns in [&judged_ns, &checker_ns.0] {
        must("ip", &["netns", "add", ns]);
        judged.namespaces.push(ns.clone());
    }
    let device = open_tap(&judged_tap);
    let socket = judged.dir.join("j.sock");
    let forwarder = Forwarder::start_on_device(&socket, 22, device, (0, 0)).unwrap();
    judged.ns = Some(judged_ns.clone());
    judged.address = GUEST_ADDRESS.to_string();
    judged.port = 22;
    let pair = looking_pair(&judged, Some(checker_ns), &socket);
    pair.reach.ports(Arc::new(forwarder.ports()));
    let tool = pair.boot();
    let instance = Instance::generate();
    let look = |port: u16| tool.look_from_outside(&instance, Question::Tcp(port));
    // Its network is not there yet: no statement about a port.
    assert_eq!(look(443).unwrap_err().kind, DriverErrorKind::Unreachable);

    put_in(&judged_ns, &judged_tap);
    judged.serve("host-1");
    assert_eq!(look(22).unwrap().seen, OutsideSeen::Open);
    let closed = look(443).unwrap();
    assert_eq!(closed.seen, OutsideSeen::Closed);
    assert_eq!(closed.by.as_deref(), Some("reset"));
    let filter = |args: &[&str]| {
        let mut all = vec![
            "netns",
            "exec",
            judged_ns.as_str(),
            "iptables",
            "-A",
            "INPUT",
        ];
        all.extend(args);
        Command::new("ip")
            .args(all)
            .output()
            .is_ok_and(|output| output.status.success())
    };
    if filter(&["-p", "tcp", "--dport", "80", "-j", "DROP"])
        && filter(&["-p", "tcp", "--dport", "1023", "-j", "REJECT"])
    {
        let silent = look(80).unwrap();
        assert_eq!((silent.seen, silent.by), (OutsideSeen::NoAnswer, None));
        let rejected = look(1023).unwrap();
        assert_eq!(rejected.seen, OutsideSeen::Closed);
        assert_eq!(rejected.by.as_deref(), Some("icmp_3_3"));
    } else {
        eprintln!("checker_pair: no packet filter here: dropped and rejected ports not tried");
    }
    ssh_looks(&mut judged, &pair);
    pair.checker.stop();
}

fn new_judged(tag: &str) -> Judged {
    // Short: the paths of socket files have little room.
    let dir = PathBuf::from(format!("/tmp/sxck-{tag}{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    // An account of the test's reads the key file there.
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
    must(
        "ssh-keygen",
        &[
            "-q",
            "-t",
            "ed25519",
            "-N",
            "",
            "-f",
            dir.join("id").to_str().unwrap(),
        ],
    );
    Judged {
        dir,
        ns: None,
        address: "127.0.0.1".to_string(),
        port: free_port(),
        sshd: None,
        account: None,
        namespaces: Vec::new(),
    }
}

fn anything_missing(programs: &[&str]) -> bool {
    for program in programs {
        if which(program).is_none() {
            skip(&format!("{program} is not installed"));
            return true;
        }
    }
    false
}

#[test]
fn over_loopback() {
    if anything_missing(&["ssh", "sshd", "ssh-keygen"]) {
        return;
    }
    let mut judged = new_judged("l");
    judged.serve("host-1");
    let socket = judged.dir.join("j.sock");
    proxy(
        UnixListener::bind(&socket).unwrap(),
        SocketAddr::from(([127, 0, 0, 1], judged.port)),
    );
    everything(&mut judged, None, &socket);
}

#[test]
#[ignore]
fn over_two_forwarders_and_two_network_stacks() {
    if !is_root() {
        return skip("must run as root");
    }
    if !Path::new("/dev/net/tun").exists() {
        return skip("/dev/net/tun is not there");
    }
    if anything_missing(&[
        "ip",
        "ssh",
        "sshd",
        "ssh-keygen",
        "useradd",
        "userdel",
        "chpasswd",
    ]) {
        return;
    }
    let id = std::process::id();
    let mut judged = new_judged("n");
    let names = |letter: &str| (format!("sxck{letter}{id}"), format!("sxc{letter}{id}"));
    let (judged_ns, judged_tap) = names("j");
    // One for each checker: the device goes with the process that had it.
    let checkers = [names("a"), names("b")];
    for ns in [&judged_ns, &checkers[0].0, &checkers[1].0] {
        must("ip", &["netns", "add", ns]);
        judged.namespaces.push(ns.clone());
    }
    let device = open_tap(&judged_tap);
    put_in(&judged_ns, &judged_tap);
    let socket = judged.dir.join("j.sock");
    let forwarder = Forwarder::start_on_device(&socket, 22, device, (20, 20)).unwrap();
    judged.ns = Some(judged_ns);
    judged.address = GUEST_ADDRESS.to_string();
    judged.port = 22;
    judged.serve("host-1");
    let [first, second] = checkers;
    everything(&mut judged, Some(first), &socket);

    // With a password; and one that is wrong is a login that failed.
    let account = format!("sxck{id}");
    must("useradd", &["-m", "-s", "/bin/sh", &account]);
    judged.account = Some(account.clone());
    let password = format!("pw-{}", &sha_hex(account.as_bytes())[..16]);
    let mut chpasswd = Command::new("chpasswd")
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    chpasswd
        .stdin
        .take()
        .unwrap()
        .write_all(format!("{account}:{password}\n").as_bytes())
        .unwrap();
    assert!(chpasswd.wait().unwrap().success());
    let pair = Pair::start(
        &judged,
        "p",
        json!({"version": 1, "user": account, "password": password}),
        Some(second),
        &socket,
        &[],
        &COMMANDS,
    );
    let tool = pair.boot();
    let ran = tool
        .exec(
            &Instance::generate(),
            &Login {
                user: String::new(),
                secret: LoginSecret::Password(String::new()),
            },
            COMMANDS[4],
            Duration::from_secs(20),
        )
        .unwrap();
    assert_eq!(ran.stdout, format!("{account}\n").as_bytes());

    // From inside the checker's network there is nowhere to go: not to the
    // machine being judged, which has the same address in a network of its
    // own, and not to the forwarder.
    let gone = Command::new("ip")
        .args(["netns", "exec", &judged.namespaces[2]])
        .args(["bash", "-c", "exec 3<>/dev/tcp/192.168.127.1/22"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    assert!(!ended_well_within(gone, Duration::from_secs(3)));
    pair.checker.stop();
    assert!(!String::from_utf8_lossy(&pair.checker.noise()).contains(&password));
    assert!(forwarder.stats().conns_opened > 0);
}

fn ended_well_within(mut child: Child, limit: Duration) -> bool {
    let deadline = Instant::now() + limit;
    while Instant::now() < deadline {
        if let Some(status) = child.try_wait().unwrap() {
            return status.success();
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let _ = child.kill();
    let _ = child.wait();
    false
}
