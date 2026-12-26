//! A peer target's network against a real Linux network stack (MP contract
//! acceptance 7, revision 2).
//!
//! A tap device stands for the guest's network card: its kernel side is in
//! a network namespace of its own, with a real DHCP client (busybox
//! `udhcpc`) and a real `sshd` there; its descriptor is the forwarder's,
//! exactly as the frame pair is in the product. The workspace tool's
//! `--via` path logs in through the forwarder's socket file — the same
//! command line the tool runs in a workspace, minus the forwarding into
//! the workspace (the acceptance tests cover that with the local executor,
//! the real-machine suite for real). Two per cent of the data segments are
//! lost each way throughout.
//!
//! ```text
//! cargo build -p sysemble-guest
//! sudo -E env SYSEMBLE_REQUIRE_PEER_NET_ROOT=1 \
//!     cargo test -p sysemble-runtime --test peer_net_root -- --ignored --nocapture
//! ```
//!
//! Needs root, `/dev/net/tun`, `ip`, `busybox`, `sshd`, `ssh`, `ssh-keygen`,
//! `useradd`/`userdel`/`chpasswd` (an account with a password and no key is
//! made for the test and removed after it) and the tool
//! (`target/debug/sysemble-guest`, or `SYSEMBLE_GUEST_BIN`). Without them the
//! test says what is missing and passes, unless
//! `SYSEMBLE_REQUIRE_PEER_NET_ROOT=1` makes that a failure.
//!
//! It is ignored in a plain `cargo test`; CI runs it as root with
//! `SYSEMBLE_REQUIRE_PEER_NET_ROOT=1` (the step "Test the network of a peer
//! target against a real network stack" in `.github/workflows/ci.yml`).

#![cfg(target_os = "linux")]

mod support;

use std::fs;
use std::io::Read;
use std::os::fd::{FromRawFd, OwnedFd};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::Value;
use sha2::{Digest, Sha256};
use sysemble_runtime::target::peer::net::sweep::SweepEnd;
use sysemble_runtime::target::peer::net::{Forwarder, GUEST_MAC};

const GUEST_ADDRESS: &str = "192.168.127.2";

fn missing(what: &str) -> bool {
    if std::env::var_os("SYSEMBLE_REQUIRE_PEER_NET_ROOT").is_some_and(|value| value == "1") {
        panic!("peer_net_root: cannot run: {what}");
    }
    eprintln!("peer_net_root: skipped: {what}");
    true
}

fn which(program: &str) -> Option<PathBuf> {
    std::env::var_os("PATH")
        .map(|path| std::env::split_paths(&path).collect::<Vec<_>>())
        .unwrap_or_default()
        .into_iter()
        .chain([PathBuf::from("/usr/sbin"), PathBuf::from("/sbin")])
        .map(|dir| dir.join(program))
        .find(|candidate| candidate.is_file())
}

fn run(program: &str, args: &[&str]) -> std::process::Output {
    let output = Command::new(program)
        .args(args)
        .output()
        .unwrap_or_else(|error| panic!("{program}: {error}"));
    output
}

fn must(program: &str, args: &[&str]) -> String {
    let output = run(program, args);
    assert!(
        output.status.success(),
        "{program} {args:?}: {}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// Open a tap device called `name` (no packet information in front of the
/// frames).
fn open_tap(name: &str) -> OwnedFd {
    #[repr(C)]
    struct IfReq {
        name: [u8; 16],
        flags: libc::c_short,
        pad: [u8; 22],
    }
    // SAFETY: a plain open of a device file.
    let fd = unsafe { libc::open(c"/dev/net/tun".as_ptr(), libc::O_RDWR | libc::O_CLOEXEC) };
    assert!(fd >= 0, "/dev/net/tun: {}", std::io::Error::last_os_error());
    // SAFETY: `fd` was just opened and is owned from here on.
    let owned = unsafe { OwnedFd::from_raw_fd(fd) };
    let mut request = IfReq {
        name: [0; 16],
        flags: (libc::IFF_TAP | libc::IFF_NO_PI) as libc::c_short,
        pad: [0; 22],
    };
    request.name[..name.len()].copy_from_slice(name.as_bytes());
    // SAFETY: TUNSETIFF reads and writes one `ifreq`, which `IfReq` lays
    // out (name, flags, the rest of the union).
    let result = unsafe { libc::ioctl(fd, libc::TUNSETIFF, &mut request as *mut IfReq) };
    assert!(
        result >= 0,
        "TUNSETIFF: {}",
        std::io::Error::last_os_error()
    );
    owned
}

struct Scene {
    dir: PathBuf,
    ns: String,
    sshd: Option<Child>,
    /// The account with a password and no key, made for the test.
    user: Option<String>,
}

impl Drop for Scene {
    fn drop(&mut self) {
        if let Some(mut sshd) = self.sshd.take() {
            let _ = sshd.kill();
            let _ = sshd.wait();
        }
        if let Some(user) = self.user.take() {
            let _ = run("userdel", &["-r", &user]);
        }
        // Deleting the namespace deletes the tap device in it.
        let _ = run("ip", &["netns", "del", &self.ns]);
        support::remove_tree(&self.dir);
    }
}

fn in_ns(ns: &str, args: &[&str]) -> std::process::Output {
    let mut all = vec!["netns", "exec", ns];
    all.extend_from_slice(args);
    run("ip", &all)
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn random_bytes(len: usize, seed: u32) -> Vec<u8> {
    let mut state = seed | 1;
    (0..len)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            state as u8
        })
        .collect()
}

/// The login file the tool reads (and removes, as it does with the one the
/// runtime leaves it).
fn write_login(dir: &Path) {
    let path = dir.join("login.json");
    fs::write(
        &path,
        format!(
            "{{\"version\":1,\"user\":\"root\",\"key\":\"{}\"}}",
            dir.join("id").display()
        ),
    )
    .unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
}

/// One call of the tool with the login file `login` (its JSON): the answer
/// it printed, error or not.
fn tool_as(
    binary: &Path,
    scene: &Scene,
    socket: &Path,
    login: &str,
    subcommand: &str,
    extra: &[&str],
) -> Value {
    let path = scene.dir.join("login.json");
    fs::write(&path, login).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    let output = Command::new(binary)
        .arg("target")
        .arg(subcommand)
        .arg("--state-dir")
        .arg(scene.dir.join("tool-state"))
        .arg("--via")
        .arg(socket)
        .arg("--login")
        .arg(&path)
        .args(extra)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&output.stdout);
    serde_json::from_str(text.trim()).unwrap_or_else(|_| {
        panic!(
            "{subcommand}: not an answer: {text}\n{}",
            String::from_utf8_lossy(&output.stderr)
        )
    })
}

/// One call of the tool, as the runtime makes it for a peer target: the
/// answer it printed.
fn tool(
    binary: &Path,
    scene: &Scene,
    socket: &Path,
    subcommand: &str,
    extra: &[&str],
    ssh_wrapper: Option<&Path>,
) -> Value {
    write_login(&scene.dir);
    let mut command = Command::new(binary);
    command
        .arg("target")
        .arg(subcommand)
        .arg("--state-dir")
        .arg(scene.dir.join("tool-state"))
        .arg("--via")
        .arg(socket)
        .arg("--login")
        .arg(scene.dir.join("login.json"))
        .args(extra);
    if let Some(wrapper) = ssh_wrapper {
        command.env("SYSEMBLE_TARGET_SSH", wrapper);
    }
    let output = command.output().unwrap();
    let text = String::from_utf8_lossy(&output.stdout);
    let answer: Value = serde_json::from_str(text.trim()).unwrap_or_else(|_| {
        panic!(
            "{subcommand}: not an answer: {text}\n{}",
            String::from_utf8_lossy(&output.stderr)
        )
    });
    assert!(answer.get("error").is_none(), "{subcommand}: {answer}");
    answer
}

#[test]
#[ignore]
fn the_network_of_a_peer_target_against_a_real_stack() {
    // SAFETY: a plain query.
    if unsafe { libc::geteuid() } != 0 && missing("must run as root") {
        return;
    }
    for program in [
        "ip",
        "busybox",
        "sshd",
        "ssh",
        "ssh-keygen",
        "useradd",
        "userdel",
        "chpasswd",
    ] {
        if which(program).is_none() && missing(&format!("{program} is not installed")) {
            return;
        }
    }
    if !Path::new("/dev/net/tun").exists() && missing("/dev/net/tun is not there") {
        return;
    }
    let binary = std::env::var_os("SYSEMBLE_GUEST_BIN")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/debug/sysemble-guest")
        });
    if !binary.is_file() && missing(&format!("{} is not built", binary.display())) {
        return;
    }
    // As the tool finds itself.
    let binary = fs::canonicalize(&binary).unwrap();
    let sshd_program = which("sshd").unwrap();

    let id = std::process::id();
    let dir = PathBuf::from(format!("/tmp/sx-pn-{id}"));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("target")).unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
    let ns = format!("sxpn{id}");
    let tap = format!("sxpt{id}");
    let mut scene = Scene {
        dir: dir.clone(),
        ns: ns.clone(),
        sshd: None,
        user: None,
    };

    // The card: its descriptor ours, its kernel side the guest's.
    must("ip", &["netns", "add", &ns]);
    let device = open_tap(&tap);
    must("ip", &["link", "set", &tap, "netns", &ns]);
    must("ip", &["-n", &ns, "link", "set", "lo", "up"]);
    must(
        "ip",
        &["-n", &ns, "link", "set", &tap, "address", GUEST_MAC],
    );
    must("ip", &["-n", &ns, "link", "set", &tap, "up"]);

    let socket = dir.join("net.sock");
    let forwarder = Forwarder::start_on_device(&socket, 22, device, (20, 20)).unwrap();
    assert_eq!(
        fs::metadata(&socket).unwrap().permissions().mode() & 0o777,
        0o600,
        "the socket file is the runtime user's alone"
    );

    // DHCP: a real client gets the one address.
    let script = dir.join("udhcpc.sh");
    fs::write(
        &script,
        "#!/bin/sh\ncase \"$1\" in\n  bound|renew)\n    ip addr flush dev \"$interface\"\n    ip addr add \"$ip/$mask\" dev \"$interface\"\n    [ -n \"$router\" ] && ip route replace default via \"$router\" dev \"$interface\"\n    echo \"router=$router dns=$dns\" > \"$(dirname \"$0\")/lease.txt\"\n    ;;\nesac\nexit 0\n",
    )
    .unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o700)).unwrap();
    let dhcp = in_ns(
        &ns,
        &[
            "busybox",
            "udhcpc",
            "-i",
            &tap,
            "-n",
            "-q",
            "-f",
            "-t",
            "5",
            "-T",
            "1",
            "-s",
            script.to_str().unwrap(),
        ],
    );
    assert!(
        dhcp.status.success(),
        "udhcpc: {}{}",
        String::from_utf8_lossy(&dhcp.stdout),
        String::from_utf8_lossy(&dhcp.stderr)
    );
    let address = String::from_utf8_lossy(&in_ns(&ns, &["ip", "-4", "addr", "show", &tap]).stdout)
        .into_owned();
    assert!(
        address.contains(&format!("{GUEST_ADDRESS}/24")),
        "{address}"
    );
    // A router, no name server.
    let lease = fs::read_to_string(dir.join("lease.txt")).unwrap();
    assert_eq!(lease.trim(), "router=192.168.127.1 dns=", "{lease}");
    assert!(forwarder.stats().address_given);

    // Every port of a real stack that listens on two: with nothing in the
    // way, behind a filter that remembers connections and drops, and behind
    // one that rejects.
    let sweep = |what: &str| {
        let began = std::time::Instant::now();
        let answer = forwarder.ports().sweep(Duration::from_secs(120), &|| true);
        println!(
            "every port, {what}: open {:?}, {} refused, {} silent, {:?} in {:.1} s",
            answer.open,
            answer.refused,
            answer.silent,
            answer.end,
            began.elapsed().as_secs_f32()
        );
        assert_eq!(answer.end, SweepEnd::Whole, "{what}");
        answer
    };
    let mut listeners: Vec<Child> = ["8080", "47021"]
        .iter()
        .map(|port| {
            Command::new("ip")
                .args(["netns", "exec", &ns, "busybox", "httpd", "-f", "-p", port])
                .arg("-h")
                .arg(&dir)
                .stdin(Stdio::null())
                .spawn()
                .unwrap()
        })
        .collect();
    std::thread::sleep(Duration::from_millis(500));
    let open = sweep("nothing in the way");
    assert_eq!((open.open, open.refused), (vec![8080, 47021], 65533));
    if which("iptables").is_some() {
        let filter = |rules: &[&[&str]]| {
            for rule in rules {
                let ran = in_ns(&ns, &[&["iptables"], *rule].concat());
                assert!(
                    ran.status.success(),
                    "iptables {rule:?}: {}",
                    String::from_utf8_lossy(&ran.stderr)
                );
            }
        };
        let established = &[
            "-A",
            "INPUT",
            "-m",
            "conntrack",
            "--ctstate",
            "ESTABLISHED",
            "-j",
            "ACCEPT",
        ][..];
        let one = &[
            "-A", "INPUT", "-p", "tcp", "--dport", "8080", "-j", "ACCEPT",
        ][..];
        filter(&[
            established,
            one,
            &["-A", "INPUT", "-p", "tcp", "-j", "DROP"],
        ]);
        let dropped = sweep("the others dropped");
        assert_eq!((dropped.open, dropped.silent), (vec![8080], 65534));
        filter(&[
            &["-F", "INPUT"],
            one,
            &["-A", "INPUT", "-p", "tcp", "-j", "REJECT"],
        ]);
        let rejected = sweep("the others rejected");
        assert_eq!(rejected.open, vec![8080]);
        // Remembered, and let through: the table must not fill up.
        filter(&[
            &["-F", "INPUT"],
            &[
                "-A",
                "INPUT",
                "-m",
                "conntrack",
                "--ctstate",
                "NEW,ESTABLISHED",
                "-j",
                "ACCEPT",
            ],
        ]);
        let remembered = sweep("each one remembered");
        assert_eq!(remembered.open, vec![8080, 47021]);
        filter(&[&["-F", "INPUT"]]);
    }
    for listener in &mut listeners {
        let _ = listener.kill();
        let _ = listener.wait();
    }

    // A real sshd, with a key for root.
    let key = dir.join("id");
    must(
        "ssh-keygen",
        &["-q", "-t", "ed25519", "-N", "", "-f", key.to_str().unwrap()],
    );
    let host_key = dir.join("host");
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
    fs::copy(dir.join("id.pub"), dir.join("authorized_keys")).unwrap();
    let config = dir.join("sshd_config");
    fs::write(
        &config,
        format!(
            "Port 22\nListenAddress {GUEST_ADDRESS}\nHostKey {host}\nPidFile {dir}/sshd.pid\nAuthorizedKeysFile {dir}/authorized_keys\nPermitRootLogin prohibit-password\nPasswordAuthentication yes\nKbdInteractiveAuthentication no\nUsePAM no\nStrictModes no\n",
            host = host_key.display(),
            dir = dir.display(),
        ),
    )
    .unwrap();
    // An account with a password and no key (removed with the scene).
    let user = format!("sxpw{id}");
    must("useradd", &["-m", "-s", "/bin/sh", &user]);
    scene.user = Some(user.clone());
    let password = format!(
        "pw-{}",
        sha256_hex(format!("{id}-{dir:?}").as_bytes())
            .get(..16)
            .unwrap()
    );
    let mut chpasswd = Command::new("chpasswd")
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    {
        use std::io::Write;
        let mut stdin = chpasswd.stdin.take().unwrap();
        stdin
            .write_all(format!("{user}:{password}\n").as_bytes())
            .unwrap();
    }
    assert!(chpasswd.wait().unwrap().success());
    fs::create_dir_all("/run/sshd").unwrap();
    scene.sshd = Some(
        Command::new("ip")
            .args(["netns", "exec", &ns])
            .arg(&sshd_program)
            .args(["-D", "-e", "-f"])
            .arg(&config)
            .stdout(Stdio::null())
            .stderr(fs::File::create(dir.join("sshd.log")).unwrap())
            .spawn()
            .unwrap(),
    );

    // The ssh command line the tool runs, recorded on the way.
    let wrapper = dir.join("ssh-wrapper.sh");
    fs::write(
        &wrapper,
        format!(
            "#!/bin/sh\nfor a in \"$@\"; do printf '%s\\n' \"$a\"; done >> {dir}/ssh-args.txt\necho --- >> {dir}/ssh-args.txt\nexec ssh \"$@\"\n",
            dir = dir.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o700)).unwrap();

    // A command, as soon as sshd answers.
    let command_file = dir.join("command");
    fs::write(&command_file, "echo hello; uname -s").unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    let answer = loop {
        write_login(&dir);
        let mut command = Command::new(&binary);
        command
            .args(["target", "exec", "--state-dir"])
            .arg(dir.join("tool-state"))
            .arg("--via")
            .arg(&socket)
            .arg("--login")
            .arg(dir.join("login.json"))
            .args(["--timeout-s", "20", "--command"])
            .arg(&command_file)
            .arg("--stdout")
            .arg(dir.join("out"))
            .arg("--stderr")
            .arg(dir.join("err"))
            .env("SYSEMBLE_TARGET_SSH", &wrapper);
        let output = command.output().unwrap();
        let answer: Value = serde_json::from_str(String::from_utf8_lossy(&output.stdout).trim())
            .unwrap_or(Value::Null);
        if answer.is_object() && answer.get("error").is_none() {
            break answer;
        }
        eprintln!(
            "peer_net_root: not yet: {answer} {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
        assert!(
            Instant::now() < deadline,
            "{answer}\n{}\n{}",
            String::from_utf8_lossy(&output.stderr),
            fs::read_to_string(dir.join("sshd.log")).unwrap_or_default()
        );
        std::thread::sleep(Duration::from_millis(500));
    };
    assert_eq!(answer["exit_code"], 0, "{answer}");
    assert_eq!(
        fs::read_to_string(dir.join("out")).unwrap(),
        "hello\nLinux\n"
    );

    // The command line: the tool's own `target connect` through the socket
    // file, no address or port of the workspace's own.
    let recorded = fs::read_to_string(dir.join("ssh-args.txt")).unwrap();
    let first: Vec<&str> = recorded.split("---\n").next().unwrap().lines().collect();
    let proxy = format!(
        "ProxyCommand={} target connect --socket {}",
        binary.display(),
        socket.display()
    );
    assert!(first.contains(&proxy.as_str()), "{first:?}");
    assert!(first.contains(&"root@sysemble-peer"), "{first:?}");
    assert!(!recorded.contains("127.0.0.1"), "{recorded}");
    assert!(!first.contains(&"-p"), "{first:?}");
    assert!(!recorded.contains("ProxyCommand=none"), "{recorded}");
    for option in [
        "StrictHostKeyChecking=no",
        "UserKnownHostsFile=/dev/null",
        "GlobalKnownHostsFile=/dev/null",
    ] {
        assert!(first.contains(&option), "{option}: {first:?}");
    }

    // Files both ways, 8 MiB each, the digests checked on both sides.
    let up = random_bytes(8 << 20, 7);
    fs::write(dir.join("up.bin"), &up).unwrap();
    let put = tool(
        &binary,
        &scene,
        &socket,
        "put",
        &[
            "--timeout-s",
            "120",
            "--from",
            dir.join("up.bin").to_str().unwrap(),
            "--to",
            dir.join("target/up.bin").to_str().unwrap(),
        ],
        None,
    );
    assert_eq!(put["bytes"], up.len());
    assert_eq!(put["sha256"], sha256_hex(&up));
    assert_eq!(fs::read(dir.join("target/up.bin")).unwrap(), up);
    let down = random_bytes(8 << 20, 11);
    fs::write(dir.join("target/down.bin"), &down).unwrap();
    let get = tool(
        &binary,
        &scene,
        &socket,
        "get",
        &[
            "--timeout-s",
            "120",
            "--from",
            dir.join("target/down.bin").to_str().unwrap(),
            "--to",
            dir.join("down.bin").to_str().unwrap(),
        ],
        None,
    );
    assert_eq!(get["sha256"], sha256_hex(&down));
    assert_eq!(fs::read(dir.join("down.bin")).unwrap(), down);

    // Four at once.
    let calls: Vec<_> = (0..4)
        .map(|index| {
            let binary = binary.clone();
            let dir = dir.clone();
            let socket = socket.clone();
            std::thread::spawn(move || {
                let data = random_bytes(2 << 20, 100 + index);
                let target = dir.join(format!("target/four-{index}.bin"));
                fs::write(&target, &data).unwrap();
                let back = dir.join(format!("four-{index}.bin"));
                let login = dir.join(format!("login-{index}.json"));
                fs::write(
                    &login,
                    format!(
                        "{{\"version\":1,\"user\":\"root\",\"key\":\"{}\"}}",
                        dir.join("id").display()
                    ),
                )
                .unwrap();
                fs::set_permissions(&login, fs::Permissions::from_mode(0o600)).unwrap();
                let output = Command::new(&binary)
                    .args(["target", "get", "--state-dir"])
                    .arg(dir.join("tool-state"))
                    .arg("--via")
                    .arg(&socket)
                    .arg("--login")
                    .arg(&login)
                    .args(["--timeout-s", "120", "--from"])
                    .arg(&target)
                    .arg("--to")
                    .arg(&back)
                    .output()
                    .unwrap();
                let answer: Value =
                    serde_json::from_str(String::from_utf8_lossy(&output.stdout).trim()).unwrap();
                assert!(answer.get("error").is_none(), "{answer}");
                assert_eq!(fs::read(&back).unwrap(), data);
            })
        })
        .collect();
    for call in calls {
        call.join().unwrap();
    }

    // With a password and no key: a command, a file each way; a wrong
    // password does not get in.
    let login = format!("{{\"version\":1,\"user\":\"{user}\",\"password\":\"{password}\"}}");
    let command_file = dir.join("command-pw");
    fs::write(&command_file, "id -un").unwrap();
    let out = dir.join("out-pw");
    let err = dir.join("err-pw");
    let answer = tool_as(
        &binary,
        &scene,
        &socket,
        &login,
        "exec",
        &[
            "--timeout-s",
            "30",
            "--command",
            command_file.to_str().unwrap(),
            "--stdout",
            out.to_str().unwrap(),
            "--stderr",
            err.to_str().unwrap(),
        ],
    );
    assert_eq!(answer["exit_code"], 0, "{answer}");
    assert_eq!(fs::read_to_string(&out).unwrap().trim(), user);
    let home = PathBuf::from(format!("/home/{user}"));
    let up = random_bytes(1 << 20, 23);
    fs::write(dir.join("up-pw.bin"), &up).unwrap();
    let put = tool_as(
        &binary,
        &scene,
        &socket,
        &login,
        "put",
        &[
            "--timeout-s",
            "60",
            "--from",
            dir.join("up-pw.bin").to_str().unwrap(),
            "--to",
            home.join("up.bin").to_str().unwrap(),
        ],
    );
    assert_eq!(put["sha256"], sha256_hex(&up), "{put}");
    assert_eq!(fs::read(home.join("up.bin")).unwrap(), up);
    let down = random_bytes(1 << 20, 29);
    fs::write(home.join("down.bin"), &down).unwrap();
    must("chown", &[&user, home.join("down.bin").to_str().unwrap()]);
    let get = tool_as(
        &binary,
        &scene,
        &socket,
        &login,
        "get",
        &[
            "--timeout-s",
            "60",
            "--from",
            home.join("down.bin").to_str().unwrap(),
            "--to",
            dir.join("down-pw.bin").to_str().unwrap(),
        ],
    );
    assert_eq!(get["sha256"], sha256_hex(&down), "{get}");
    assert_eq!(fs::read(dir.join("down-pw.bin")).unwrap(), down);
    let wrong = format!("{{\"version\":1,\"user\":\"{user}\",\"password\":\"not-{password}\"}}");
    let refused = tool_as(
        &binary,
        &scene,
        &socket,
        &wrong,
        "exec",
        &[
            "--timeout-s",
            "30",
            "--command",
            command_file.to_str().unwrap(),
            "--stdout",
            out.to_str().unwrap(),
            "--stderr",
            err.to_str().unwrap(),
        ],
    );
    assert!(
        refused.get("error").is_some(),
        "a wrong password got in: {refused}"
    );

    // Out of the guest: to the gateway's other ports, to an address
    // elsewhere — nothing gets through, and it is counted.
    let before = forwarder.stats();
    for target in [
        "192.168.127.1/80",
        "192.168.127.1/23",
        "1.1.1.1/443",
        "10.0.2.2/22",
    ] {
        let tried = in_ns(
            &ns,
            &[
                "timeout",
                "4",
                "bash",
                "-c",
                &format!("exec 3<>/dev/tcp/{target}"),
            ],
        );
        assert!(!tried.status.success(), "{target} got through");
    }
    let after = forwarder.stats();
    assert!(
        after.drop_to_gateway >= before.drop_to_gateway + 2,
        "{after:?}"
    );
    assert!(after.drop_outbound >= before.drop_outbound + 2, "{after:?}");

    // The loss was there, and was made up for.
    assert!(
        after.test_dropped > 0 && after.test_dropped_in > 0,
        "{after:?}"
    );
    assert!(
        after.fast_retransmits + after.rto_retransmits > 0,
        "{after:?}"
    );
    eprintln!("peer_net_root: {after:?}");

    // The socket file goes with the forwarder.
    drop(forwarder);
    assert!(!socket.exists());
    let mut log = String::new();
    let _ = fs::File::open(dir.join("sshd.log")).and_then(|mut file| file.read_to_string(&mut log));
    drop(scene);
    let _ = log;
}
