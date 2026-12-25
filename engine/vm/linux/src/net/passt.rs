//! passt: the network of a machine that may go out.

use std::ffi::OsString;
use std::io;
use std::net::{Ipv4Addr, TcpListener};
use std::os::fd::{AsRawFd, OwnedFd, RawFd};
use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use super::GuestNet;
use crate::error::HelperError;
use crate::sys::{self, os, ManagedChild};

const ATTEMPTS: usize = 5;
const START_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Debug)]
pub struct Passt {
    child: ManagedChild,
    /// The port on 127.0.0.1 that it forwards to the guest's port 22; `None`:
    /// nothing leads into the guest.
    pub port: Option<u16>,
    left_at: Option<Instant>,
}

impl Passt {
    /// Start it and wait until it holds its port. The second value is QEMU's end
    /// of the connection; passt leaves when the last copy of it is closed.
    pub fn start(
        program: &Path,
        net: &GuestNet,
        logs: &Path,
    ) -> Result<(Self, OwnedFd), HelperError> {
        Self::start_on(program, net, logs, &mut || free_port().map(Some))
    }

    /// The same for a card that only leads out.
    pub fn start_outbound(
        program: &Path,
        net: &GuestNet,
        logs: &Path,
    ) -> Result<(Self, OwnedFd), HelperError> {
        Self::start_on(program, net, logs, &mut || Ok(None))
    }

    /// passt cannot choose a port by itself, and between our choice and its
    /// `bind` another program can take it.
    fn start_on(
        program: &Path,
        net: &GuestNet,
        logs: &Path,
        choose: &mut dyn FnMut() -> io::Result<Option<u16>>,
    ) -> Result<(Self, OwnedFd), HelperError> {
        let failed = |error: io::Error| {
            HelperError::vm(format!(
                "cannot start passt ({}): {error}",
                program.display()
            ))
        };
        let log = logs.join("passt.log");
        let pid_file = sys::temporary_dir().map_err(failed)?.join(pid_file_name());
        let mut taken = Vec::new();
        while taken.len() < ATTEMPTS {
            let port = choose().map_err(failed)?;
            let (qemu, own) = sys::stream_pair().map_err(failed)?;
            match std::fs::remove_file(&pid_file) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(failed(error)),
                _ => {}
            }
            let arguments = arguments(net, port, own.as_raw_fd(), &pid_file);
            let inherited = [own.as_raw_fd()];
            let mut child =
                ManagedChild::spawn(program, &arguments, &inherited, &log).map_err(failed)?;
            drop(own);
            let ready = wait_until_ready(&mut child, &pid_file);
            let _ = std::fs::remove_file(&pid_file);
            if ready {
                let passt = Self {
                    child,
                    port,
                    left_at: None,
                };
                return Ok((passt, qemu));
            }
            let Some(status) = child.poll() else {
                return Err(HelperError::vm(format!(
                    "passt was not ready within {} s: {}",
                    START_TIMEOUT.as_secs(),
                    child.log_tail()
                )));
            };
            let said = child.log_tail();
            let Some(port) = port.filter(|port| said.contains("already in use") || is_taken(*port))
            else {
                // It has no way to go on without one, unlike virtiofsd.
                let hint = if said.contains("user namespace") {
                    "\nThis system does not let passt make a user namespace. Without one no \
                     machine can reach the network; a workspace with `--egress off` works."
                } else {
                    ""
                };
                return Err(HelperError::vm(format!(
                    "passt did not start ({status}): {said}{hint}"
                )));
            };
            taken.push(port.to_string());
        }
        Err(HelperError::vm(format!(
            "passt found no port on 127.0.0.1 for SSH: other programs took {} before it could",
            taken.join(", ")
        )))
    }

    /// Why the machine has lost its network. passt also leaves, without an
    /// error, when QEMU closes its end, and that happens a moment before QEMU
    /// itself has gone: only if it is still being asked about later was this
    /// something else.
    pub fn failure(&mut self) -> Option<String> {
        let status = self.child.poll()?;
        let left_at = *self.left_at.get_or_insert_with(Instant::now);
        if status.success() && left_at.elapsed() < Duration::from_secs(2) {
            return None;
        }
        Some(
            format!("passt ended ({status}): {}", self.child.log_tail())
                .trim_end_matches([':', ' '])
                .to_owned(),
        )
    }

    pub fn end(&mut self, grace: Duration) {
        self.child.end(grace);
    }
}

/// This start's alone: a workspace's and a target's can come together.
fn pid_file_name() -> String {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    format!(
        "passt-{}-{}.pid",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )
}

/// passt writes its process ID there once everything is set up, its listening
/// socket included. A successful connection to the port would not say whose
/// port it is.
fn wait_until_ready(child: &mut ManagedChild, pid_file: &Path) -> bool {
    let deadline = Instant::now() + START_TIMEOUT;
    while Instant::now() < deadline {
        if std::fs::metadata(pid_file).is_ok_and(|found| found.len() > 0) {
            return true;
        }
        if child.wait_for(Duration::from_millis(1)).is_some() {
            return false;
        }
    }
    false
}

fn free_port() -> io::Result<u16> {
    Ok(TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?
        .local_addr()?
        .port())
}

fn is_taken(port: u16) -> bool {
    TcpListener::bind((Ipv4Addr::LOCALHOST, port))
        .is_err_and(|error| error.kind() == io::ErrorKind::AddrInUse)
}

/// IPv4 only, like the subnet and the guest's firewall. DHCP stays on: the
/// image waits for an address before its bootstrap sets the static one.
fn arguments(net: &GuestNet, port: Option<u16>, socket: RawFd, pid_file: &Path) -> Vec<OsString> {
    let mut arguments: Vec<OsString> = [
        "--foreground",
        "--quiet",
        "--ipv4-only",
        // Otherwise the gateway's address leads to the host's own 127.0.0.1.
        "--no-map-gw",
    ]
    .map(os)
    .into();
    for (name, value) in [
        ("--address", net.address.to_string()),
        ("--netmask", net.prefix.to_string()),
        ("--gateway", net.gateway.to_string()),
        ("--dns-forward", net.resolver().to_string()),
        ("--udp-ports", "none".to_owned()),
        (
            "--tcp-ports",
            port.map_or("none".to_owned(), |port| {
                format!("{}/{port}:22", Ipv4Addr::LOCALHOST)
            }),
        ),
        ("--fd", socket.to_string()),
    ] {
        arguments.extend([os(name), os(value)]);
    }
    arguments.extend([os("--pid"), os(pid_file)]);
    arguments
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::sys::tests::TempDir;
    use std::path::PathBuf;
    use std::process::Command;

    /// A program for the tests. A shell writes it: if this process did, a child
    /// that another test starts at that moment would hold the file open for
    /// writing, and it could not be run.
    pub(in crate::net) fn script(directory: &TempDir, text: &str) -> PathBuf {
        let path = directory.0.join("program");
        let written = Command::new("/bin/sh")
            .args([
                "-c",
                "printf '#!/bin/sh\\n%s\\n' \"$1\" > \"$2\" && chmod 700 \"$2\"",
                "sh",
            ])
            .arg(text)
            .arg(&path)
            .status()
            .expect("a shell");
        assert!(written.success());
        path
    }

    /// Fails like passt when somebody listens on its port, and otherwise says
    /// that it is ready and stays.
    pub(in crate::net) const PRETEND_PASST: &str = r#"
        while [ $# -gt 0 ]; do
            case $1 in
                --tcp-ports) port=${2#127.0.0.1/}; port=${port%:22}; shift ;;
                --fd) fd=$2; shift ;;
                --pid) pid=$2; shift ;;
            esac
            shift
        done
        test -e "/proc/self/fd/$fd" || { echo "no descriptor $fd"; exit 1; }
        if grep -q "$(printf '0100007F:%04X 00000000:0000 0A' "$port")" /proc/net/tcp; then
            echo "Listen failed for HOST TCP port 127.0.0.1/$port: Address already in use"
            exit 1
        fi
        echo "$pid" > "${0%/*}/pid-file"
        echo $$ > "$pid"
        exec sleep 60"#;

    fn error_of(result: Result<(Passt, OwnedFd), HelperError>) -> HelperError {
        result.expect_err("no passt")
    }

    #[test]
    fn the_arguments_keep_dhcp_and_hide_the_hosts_own_services() {
        let net = GuestNet {
            address: Ipv4Addr::new(192, 168, 64, 207),
            ..GuestNet::default()
        };
        for (port, ports) in [(Some(40123), "127.0.0.1/40123:22"), (None, "none")] {
            let list = arguments(&net, port, 9, Path::new("/state/logs/passt.pid"));
            let line = list.join(std::ffi::OsStr::new(" "));
            assert_eq!(
                line.to_str().expect("plain text"),
                format!(
                    "--foreground --quiet --ipv4-only --no-map-gw --address 192.168.64.207 \
                     --netmask 24 --gateway 192.168.64.1 --dns-forward 192.168.64.1 \
                     --udp-ports none --tcp-ports {ports} --fd 9 --pid /state/logs/passt.pid"
                )
            );
        }
    }

    #[test]
    fn it_is_ready_when_it_says_so() {
        let directory = TempDir::new("passt");
        let program = script(&directory, PRETEND_PASST);
        let (mut passt, _card) =
            Passt::start(&program, &GuestNet::default(), &directory.0).expect("passt");
        assert_eq!(passt.failure(), None);
        // Where its AppArmor profile lets it write, whatever the state
        // directory is, and gone once it has served.
        let file = std::fs::read_to_string(directory.0.join("pid-file")).expect("its place");
        let file = Path::new(file.trim());
        assert_eq!(
            file.parent().map(Path::to_owned),
            Some(sys::temporary_dir().expect("a directory"))
        );
        assert!(file.starts_with("/tmp/") && !file.exists(), "{file:?}");
        passt.end(Duration::ZERO);
        assert!(passt.failure().is_some());
    }

    #[test]
    fn a_port_that_was_taken_meanwhile_is_replaced() {
        let directory = TempDir::new("passt-taken");
        let program = script(&directory, PRETEND_PASST);
        let thief = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("a listener");
        let taken = thief.local_addr().expect("its address").port();
        let mut chosen = Vec::new();
        let (passt, _card) =
            Passt::start_on(&program, &GuestNet::default(), &directory.0, &mut || {
                chosen.push(if chosen.len() < 2 {
                    taken
                } else {
                    free_port()?
                });
                Ok(Some(chosen[chosen.len() - 1]))
            })
            .expect("passt on another port");
        assert_eq!(passt.port, Some(chosen[2]));
        assert_eq!(chosen.len(), 3);
    }

    #[test]
    fn it_gives_up_when_every_port_is_taken_and_says_why() {
        let directory = TempDir::new("passt-all-taken");
        let program = script(&directory, PRETEND_PASST);
        let thief = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("a listener");
        let taken = thief.local_addr().expect("its address").port();
        let error = error_of(Passt::start_on(
            &program,
            &GuestNet::default(),
            &directory.0,
            &mut || Ok(Some(taken)),
        ));
        assert_eq!(error.code, 4);
        assert_eq!(error.message.matches(&taken.to_string()).count(), ATTEMPTS);
    }

    #[test]
    fn without_a_way_in_there_is_no_port_to_lose() {
        let directory = TempDir::new("passt-out");
        let program = script(&directory, PRETEND_PASST);
        let net = GuestNet::default();
        let (passt, _card) = Passt::start_outbound(&program, &net, &directory.0).expect("passt");
        assert_eq!(passt.port, None);
        let program = script(&directory, "echo 'already in use'; exit 1");
        let error = error_of(Passt::start_outbound(&program, &net, &directory.0));
        assert!(error.message.contains("did not start"), "{error}");
    }

    #[test]
    fn another_failure_is_reported_at_once_in_its_own_words() {
        let directory = TempDir::new("passt-broken");
        let program = script(&directory, "echo 'no user namespaces here'; exit 1");
        let mut asked = 0;
        let error = error_of(Passt::start_on(
            &program,
            &GuestNet::default(),
            &directory.0,
            &mut || {
                asked += 1;
                free_port().map(Some)
            },
        ));
        assert_eq!((error.code, asked), (4, 1));
        assert!(error.message.contains("no user namespaces here"), "{error}");
    }

    #[test]
    fn without_user_namespaces_it_says_what_still_works() {
        let directory = TempDir::new("passt-userns");
        let told = |words: &str| {
            let program = script(&directory, &format!("echo \"{words}\" >&2; exit 1"));
            let net = GuestNet::default();
            error_of(Passt::start(&program, &net, &directory.0)).message
        };
        let refused = told("Couldn't create user namespace: Operation not permitted");
        assert!(refused.contains("--egress off"), "{refused}");
        let other = told("Couldn't open PID file: Permission denied");
        assert!(!other.contains("--egress off"), "{other}");
    }

    #[test]
    fn a_missing_program_is_an_error() {
        let directory = TempDir::new("passt-missing");
        let error = error_of(Passt::start(
            &directory.0.join("nothing"),
            &GuestNet::default(),
            &directory.0,
        ));
        assert!(error.message.contains("cannot start passt"), "{error}");
    }

    #[test]
    fn leaving_with_qemu_is_not_a_failure_but_leaving_alone_is() {
        let directory = TempDir::new("passt-left");
        let program = script(
            &directory,
            &PRETEND_PASST.replace("exec sleep 60", "sleep 0.1; exit 0"),
        );
        let (mut passt, _card) =
            Passt::start(&program, &GuestNet::default(), &directory.0).expect("passt");
        passt.child.wait_for(Duration::from_secs(5));
        assert_eq!(passt.failure(), None);
        passt.left_at = Instant::now().checked_sub(Duration::from_secs(3));
        assert!(passt.failure().expect("a reason").contains("passt ended"));
    }

    fn real_passt() -> PathBuf {
        crate::sys::Programs::find().passt.expect("passt")
    }

    #[test]
    #[ignore = "needs passt"]
    fn the_real_passt_loses_its_port_and_gets_another() {
        let directory = TempDir::new("passt-real-taken");
        let thief = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("a listener");
        let taken = thief.local_addr().expect("its address").port();
        let mut asked = 0;
        let (passt, _card) = Passt::start_on(
            &real_passt(),
            &GuestNet::default(),
            &directory.0,
            &mut || {
                asked += 1;
                if asked < 3 {
                    Ok(Some(taken))
                } else {
                    free_port().map(Some)
                }
            },
        )
        .expect("passt on another port");
        assert_eq!(asked, 3);
        assert!(is_taken(passt.port.expect("one")), "passt does not listen");
    }

    #[test]
    #[ignore = "needs passt"]
    fn the_real_passt_leaves_when_its_connection_closes() {
        let directory = TempDir::new("passt-real-leaves");
        let (mut passt, card) =
            Passt::start(&real_passt(), &GuestNet::default(), &directory.0).expect("passt");
        assert_eq!(passt.failure(), None);
        drop(card);
        let status = passt.child.wait_for(Duration::from_secs(5));
        assert!(status.expect("it has left").success());
        assert_eq!(passt.failure(), None);
    }
}
