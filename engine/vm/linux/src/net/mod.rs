//! The machine's network, without root (design 0037 §4).
//!
//! | which machine | network |
//! |---|---|
//! | a closed runner, `--egress off` | QEMU's own user network with `restrict=on` |
//! | a workspace that may go out | passt |
//! | `--net-fd` | the datagram socket the runtime handed over |
//! | a target's second card, `--outbound-mac` | passt, with nothing leading in |
//!
//! With the first two, the helper listens on a Unix socket and joins every
//! connection to the guest's port 22 through a temporary port on 127.0.0.1.

mod bridge;
mod guest;
mod passt;
pub mod relay;

use std::ffi::OsString;
use std::io;
use std::net::Ipv4Addr;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::path::Path;
use std::time::Duration;

use bridge::Bridge;
pub use guest::GuestNet;
use passt::Passt;

use crate::error::HelperError;
use crate::options::ServeOptions;
use crate::qmp::Qmp;
use crate::sys::{self, os, Programs};

/// The `id=` of the netdev; the network card in `qemu` refers to it.
pub const NETDEV_ID: &str = "net0";

const MONITOR_TIMEOUT: Duration = Duration::from_secs(5);

/// Refuse a machine whose network needs a program that is not installed.
pub fn check(options: &ServeOptions, programs: &Programs) -> Result<(), HelperError> {
    if let Some(fd) = options.net_fd {
        // The runtime left it open for us; from here on only QEMU gets it.
        return close_on_exec(fd)
            .map_err(|error| HelperError::usage(format!("--net-fd {fd}: {error}")));
    }
    GuestNet::of(options)?;
    if !options.isolated() && programs.passt.is_none() {
        return Err(HelperError::environment(
            "passt is not installed (or not where SYSEMBLE_VM_PASST says): a workspace that may \
             reach the network needs it. A workspace started with --egress off works without it.",
        ));
    }
    Ok(())
}

fn close_on_exec(fd: RawFd) -> io::Result<()> {
    // SAFETY: a plain call; a number that is no descriptor only makes it fail.
    if unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[derive(Debug)]
pub struct Network {
    kind: Kind,
    /// `None` with `--net-fd`.
    bridge: Option<Bridge>,
}

/// In the last two, `card` is QEMU's end of the connection. The helper lets go
/// of it once QEMU runs, so that the other end notices when QEMU is gone.
#[derive(Debug)]
enum Kind {
    Isolated { net: GuestNet },
    Passt { passt: Passt, card: Option<OwnedFd> },
    Handed { card: Option<OwnedFd> },
}

impl Network {
    /// Everything that comes before QEMU: read `net`, take the socket file,
    /// start passt. With `--net-fd` the descriptor belongs to the network from
    /// here on.
    pub fn prepare(options: &ServeOptions, programs: &Programs) -> Result<Self, HelperError> {
        Self::prepare_in(options, programs, &sys::socket_dir)
    }

    fn prepare_in(
        options: &ServeOptions,
        programs: &Programs,
        directory: &dyn Fn() -> io::Result<std::path::PathBuf>,
    ) -> Result<Self, HelperError> {
        check(options, programs)?;
        if let Some(fd) = options.net_fd {
            // SAFETY: `check` found it open, and the runtime gave it to this
            // process for the network alone.
            let card = Some(unsafe { OwnedFd::from_raw_fd(fd) });
            return Ok(Self {
                kind: Kind::Handed { card },
                bridge: None,
            });
        }
        let (net, complaint) = GuestNet::of(options)?;
        if let Some(complaint) = complaint {
            sys::write_stderr(&format!("sysemble-vm: {complaint}"));
        }
        // First of all: a second helper for the same state directory ends here.
        let bridge = directory()
            .and_then(|directory| Bridge::bind(&directory, &options.state_dir))
            .map_err(|error| HelperError::vm(format!("cannot offer the SSH socket: {error}")))?;
        let kind = match &programs.passt {
            Some(program) if !options.isolated() => {
                let (passt, card) = Passt::start(program, &net, &options.logs_dir())?;
                Kind::Passt {
                    passt,
                    card: Some(card),
                }
            }
            _ => {
                net.write_if_missing(options)?;
                Kind::Isolated { net }
            }
        };
        Ok(Self {
            kind,
            bridge: Some(bridge),
        })
    }

    /// `-netdev …` with [`NETDEV_ID`]; asked again before every start of QEMU.
    pub fn qemu_arguments(&self) -> Vec<OsString> {
        let netdev = match &self.kind {
            Kind::Isolated { net } => user_netdev(net),
            Kind::Passt { card, .. } => format!(
                "stream,id={NETDEV_ID},server=off,addr.type=fd,addr.str={}",
                number(card)
            ),
            Kind::Handed { card } => format!(
                "dgram,id={NETDEV_ID},local.type=fd,local.str={}",
                number(card)
            ),
        };
        vec![os("-netdev"), os(netdev)]
    }

    /// The descriptors QEMU must inherit for them.
    pub fn inherited(&self) -> Vec<RawFd> {
        match &self.kind {
            Kind::Isolated { .. } => Vec::new(),
            Kind::Passt { card, .. } | Kind::Handed { card } => {
                card.iter().map(AsRawFd::as_raw_fd).collect()
            }
        }
    }

    /// QEMU ended before its monitor answered; `log` is what it printed. `true`:
    /// a port was taken, another one has been chosen, start QEMU once more.
    ///
    /// Never needed: QEMU chooses its port itself, and passt holds its own
    /// before QEMU starts.
    pub fn try_again(&mut self, _log: &str) -> Result<bool, HelperError> {
        Ok(false)
    }

    /// QEMU runs: find out what is still open, then listen on the SSH socket.
    pub fn attach(&mut self, qmp: &mut Qmp) -> Result<(), HelperError> {
        self.attach_with(|line| qmp.human(line, MONITOR_TIMEOUT))
    }

    fn attach_with(
        &mut self,
        monitor: impl FnOnce(&str) -> Result<String, String>,
    ) -> Result<(), HelperError> {
        let port = match &mut self.kind {
            Kind::Isolated { net } => {
                let answer = monitor("info usernet").map_err(|error| {
                    HelperError::vm(format!("QEMU does not say which port it uses: {error}"))
                })?;
                forwarded_port(&answer, net.address).ok_or_else(|| {
                    HelperError::vm(format!(
                        "QEMU does not forward a port to the guest: {answer}"
                    ))
                })?
            }
            Kind::Passt { passt, card } => {
                *card = None;
                passt
                    .port
                    .ok_or_else(|| HelperError::vm("passt was started without a port"))?
            }
            Kind::Handed { card } => {
                *card = None;
                return Ok(());
            }
        };
        match &mut self.bridge {
            Some(bridge) => bridge
                .serve(port)
                .map_err(|error| HelperError::vm(format!("cannot offer the SSH socket: {error}"))),
            None => Ok(()),
        }
    }

    pub fn ssh_socket(&self) -> Option<&Path> {
        self.bridge.as_ref().map(Bridge::path)
    }

    /// Why the network no longer works, if it does not. Never blocks. Ask after
    /// QEMU itself: passt follows it.
    pub fn failure(&mut self) -> Option<String> {
        if let Kind::Passt { passt, .. } = &mut self.kind {
            if let Some(reason) = passt.failure() {
                return Some(reason);
            }
        }
        self.bridge
            .as_ref()
            .filter(|bridge| bridge.failed())
            .map(|_| "the SSH socket is no longer served".to_owned())
    }

    /// End passt and the bridge and remove the socket file. More than once is fine.
    pub fn close(&mut self) {
        if let Some(bridge) = &mut self.bridge {
            bridge.close();
        }
        match &mut self.kind {
            Kind::Isolated { .. } => {}
            Kind::Passt { passt, card } => {
                *card = None;
                passt.end(Duration::from_millis(200));
            }
            Kind::Handed { card } => *card = None,
        }
    }
}

/// The second card of a target: out through the host as any program of the
/// user's, and nothing in. It has a network to itself, with the addresses of a
/// workspace's.
#[derive(Debug)]
pub struct Outbound {
    passt: Passt,
    card: Option<OwnedFd>,
}

impl Outbound {
    const NETDEV_ID: &'static str = "net1";

    pub fn check(programs: &Programs) -> Result<(), HelperError> {
        match programs.passt {
            Some(_) => Ok(()),
            None => Err(HelperError::environment(
                "passt is not installed (or not where SYSEMBLE_VM_PASST says): a target with a \
                 network card that reaches out needs it",
            )),
        }
    }

    /// Before QEMU. `logs`: where passt's own log goes.
    pub fn start(programs: &Programs, logs: &Path) -> Result<Self, HelperError> {
        Self::check(programs)?;
        let program = programs.passt.as_deref().unwrap_or(Path::new("passt"));
        let (passt, card) = Passt::start_outbound(program, &GuestNet::default(), logs)?;
        Ok(Self {
            passt,
            card: Some(card),
        })
    }

    /// The descriptor QEMU must inherit.
    pub fn card(&self) -> RawFd {
        number(&self.card)
    }

    /// QEMU's two arguments for it, given the descriptor.
    pub fn qemu_arguments(
        card: RawFd,
        mac: &impl std::fmt::Display,
    ) -> [(&'static str, String); 2] {
        let id = Self::NETDEV_ID;
        [
            (
                "-netdev",
                format!("stream,id={id},server=off,addr.type=fd,addr.str={card}"),
            ),
            (
                "-device",
                format!("virtio-net-pci,netdev={id},mac={mac},romfile="),
            ),
        ]
    }

    /// QEMU has it: from now on passt notices when QEMU is gone.
    pub fn attached(&mut self) {
        self.card = None;
    }

    /// See [`Network::failure`].
    pub fn failure(&mut self) -> Option<String> {
        self.passt.failure()
    }

    pub fn end(&mut self) {
        self.card = None;
        self.passt.end(Duration::from_millis(200));
    }
}

fn number(card: &Option<OwnedFd>) -> RawFd {
    card.as_ref().map_or(-1, AsRawFd::as_raw_fd)
}

/// Port 0: QEMU takes a free one, and no other program can come in between.
fn user_netdev(net: &GuestNet) -> String {
    format!(
        "user,id={NETDEV_ID},restrict=on,ipv6=off,net={}/{},host={},dns={},dhcpstart={address},\
         hostfwd=tcp:{}:0-{address}:22",
        net.network(),
        net.prefix,
        net.gateway,
        // Nothing answers there; it only must not be one of the other two.
        net.spare(),
        Ipv4Addr::LOCALHOST,
        address = net.address,
    )
}

/// The port in the answer to `info usernet`:
///
/// ```text
/// Hub -1 (net0):
///   Protocol[State]    FD  Source Address  Port   Dest. Address  Port RecvQ SendQ
///   TCP[HOST_FORWARD]  10       127.0.0.1 36547  192.168.64.200    22     0     0
/// ```
fn forwarded_port(answer: &str, guest: Ipv4Addr) -> Option<u16> {
    let (local, guest) = (Ipv4Addr::LOCALHOST.to_string(), guest.to_string());
    answer.lines().find_map(|line| {
        let fields: Vec<&str> = line.split_whitespace().collect();
        match fields[..] {
            ["TCP[HOST_FORWARD]", _, from, port, to, "22", ..] if from == local && to == guest => {
                port.parse().ok().filter(|port| *port != 0)
            }
            _ => None,
        }
    })
}

#[cfg(test)]
mod tests {
    use super::passt::tests::{script, PRETEND_PASST};
    use super::*;
    use crate::options::tests::sample;
    use crate::options::Mode;
    use crate::sys::tests::TempDir;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::os::fd::IntoRawFd;
    use std::os::unix::net::{UnixDatagram, UnixStream};
    use std::time::Instant;

    fn options(directory: &TempDir) -> ServeOptions {
        let mut options = sample();
        options.state_dir = directory.0.join("state");
        for path in [options.control_dir(), options.logs_dir()] {
            std::fs::create_dir_all(path).expect("a state directory");
        }
        options
    }

    fn prepare(directory: &TempDir, options: &ServeOptions, programs: &Programs) -> Network {
        Network::prepare_in(options, programs, &|| Ok(directory.0.clone())).expect("a network")
    }

    fn text(network: &Network) -> String {
        network
            .qemu_arguments()
            .join(std::ffi::OsStr::new(" "))
            .into_string()
            .expect("plain text")
    }

    /// Answers one connection with what it was sent.
    fn echo_once() -> u16 {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("a listener");
        let port = listener.local_addr().expect("its address").port();
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("a connection");
            let mut said = Vec::new();
            stream.read_to_end(&mut said).expect("what was sent");
            stream.write_all(&said).expect("room for the answer");
        });
        port
    }

    fn say(socket: &Path, words: &str) -> String {
        let mut stream = UnixStream::connect(socket).expect("the SSH socket");
        stream.write_all(words.as_bytes()).expect("room");
        stream.shutdown(std::net::Shutdown::Write).expect("an end");
        let mut answer = String::new();
        stream.read_to_string(&mut answer).expect("an answer");
        answer
    }

    fn table(guest: &str, port: u16) -> String {
        format!(
            "Hub -1 (net0):\r\n  Protocol[State]    FD  Source Address  Port   Dest. Address  Port \
             RecvQ SendQ\r\n  TCP[ESTABLISHED]   31       127.0.0.1 39999  {guest}    22     0     \
             0\r\n  TCP[HOST_FORWARD]  10       127.0.0.1 {port}  {guest}    22     0     0\r\n"
        )
    }

    #[test]
    fn a_workspace_that_may_go_out_needs_passt() {
        let directory = TempDir::new("net-check");
        let mut options = options(&directory);
        let error = check(&options, &Programs::default()).expect_err("no passt");
        assert_eq!(error.code, 3);
        assert!(error.message.contains("passt is not installed"), "{error}");
        assert!(error.message.contains("--egress off"), "{error}");

        options.egress_off = true;
        assert_eq!(check(&options, &Programs::default()), Ok(()));
        options.egress_off = false;
        options.mode = Mode::Runner;
        assert_eq!(check(&options, &Programs::default()), Ok(()));
        options.mode = Mode::Env;
        let programs = Programs {
            passt: Some("/usr/bin/passt".into()),
            ..Programs::default()
        };
        assert_eq!(check(&options, &programs), Ok(()));
    }

    #[test]
    fn an_isolated_machine_gets_qemus_restricted_network() {
        let directory = TempDir::new("net-isolated");
        let mut options = options(&directory);
        options.egress_off = true;
        std::fs::write(
            options.control_dir().join("net"),
            "address=192.168.64.207/24\ngateway=192.168.64.1\ndns=192.168.64.1\n",
        )
        .expect("a net file");
        let mut network = prepare(&directory, &options, &Programs::default());
        assert_eq!(
            text(&network),
            "-netdev user,id=net0,restrict=on,ipv6=off,net=192.168.64.0/24,host=192.168.64.1,\
             dns=192.168.64.2,dhcpstart=192.168.64.207,\
             hostfwd=tcp:127.0.0.1:0-192.168.64.207:22"
        );
        assert!(network.inherited().is_empty());

        let port = echo_once();
        network
            .attach_with(|line| {
                assert_eq!(line, "info usernet");
                Ok(table("192.168.64.207", port))
            })
            .expect("the SSH socket");
        let socket = network.ssh_socket().expect("a socket").to_owned();
        assert_eq!(say(&socket, "hello"), "hello");
        assert_eq!(network.failure(), None);
        network.close();
        network.close();
        assert!(!socket.exists());
    }

    #[test]
    fn a_monitor_that_does_not_know_the_port_is_an_error() {
        let directory = TempDir::new("net-no-port");
        let mut options = options(&directory);
        options.egress_off = true;
        let mut network = prepare(&directory, &options, &Programs::default());
        let error = network
            .attach_with(|_| Ok("Hub -1 (net0):\r\n".into()))
            .expect_err("no port");
        assert_eq!(error.code, 4);
        let error = network
            .attach_with(|_| Err("gone".into()))
            .expect_err("no monitor");
        assert!(error.message.contains("gone"), "{error}");
    }

    #[test]
    fn a_workspace_that_may_go_out_gets_passt() {
        let directory = TempDir::new("net-passt");
        let options = options(&directory);
        let programs = Programs {
            passt: Some(script(&directory, PRETEND_PASST)),
            ..Programs::default()
        };
        let mut network = prepare(&directory, &options, &programs);
        let inherited = network.inherited();
        assert_eq!(inherited.len(), 1);
        assert_eq!(
            text(&network),
            format!(
                "-netdev stream,id=net0,server=off,addr.type=fd,addr.str={}",
                inherited[0]
            )
        );
        network
            .attach_with(|_| panic!("passt's port is known without the monitor"))
            .expect("the SSH socket");
        assert!(network.inherited().is_empty());
        assert!(network.ssh_socket().expect("a socket").exists());
        assert_eq!(network.failure(), None);
        network.close();
        assert!(!network.ssh_socket().expect("its path").exists());
    }

    #[test]
    fn a_passt_that_dies_is_reported() {
        let directory = TempDir::new("net-passt-dies");
        let options = options(&directory);
        let programs = Programs {
            passt: Some(script(
                &directory,
                &PRETEND_PASST.replace("exec sleep 60", "sleep 0.1; echo 'out of luck'; exit 7"),
            )),
            ..Programs::default()
        };
        let mut network = prepare(&directory, &options, &programs);
        let reason = (0..1000).find_map(|_| {
            std::thread::sleep(Duration::from_millis(5));
            network.failure()
        });
        let reason = reason.expect("a reason");
        assert!(
            reason.contains("7") && reason.contains("out of luck"),
            "{reason}"
        );
    }

    #[test]
    fn nothing_is_left_when_passt_cannot_start() {
        let directory = TempDir::new("net-passt-broken");
        let options = options(&directory);
        let programs = Programs {
            passt: Some(script(&directory, "exit 1")),
            ..Programs::default()
        };
        Network::prepare_in(&options, &programs, &|| Ok(directory.0.clone()))
            .expect_err("no network");
        let left = std::fs::read_dir(&directory.0)
            .expect("the directory")
            .filter(|entry| {
                let name = entry.as_ref().expect("an entry").file_name();
                name.to_string_lossy().ends_with(".sock")
            })
            .count();
        assert_eq!(left, 0);
    }

    #[test]
    fn a_descriptor_from_the_runtime_goes_to_qemu_and_nowhere_else() {
        let directory = TempDir::new("net-fd");
        let mut options = options(&directory);
        options.mode = Mode::Runner;
        let (ours, theirs) = UnixDatagram::pair().expect("a pair");
        let fd = theirs.into_raw_fd();
        // SAFETY: plain calls on an open descriptor.
        unsafe { libc::fcntl(fd, libc::F_SETFD, 0) };
        options.net_fd = Some(fd);
        let mut network = prepare(&directory, &options, &Programs::default());
        // SAFETY: as above.
        assert_eq!(unsafe { libc::fcntl(fd, libc::F_GETFD) }, libc::FD_CLOEXEC);
        assert_eq!(
            text(&network),
            format!("-netdev dgram,id=net0,local.type=fd,local.str={fd}")
        );
        assert_eq!(network.inherited(), [fd]);
        ours.send(b"a frame").expect("somebody at the other end");
        network
            .attach_with(|_| panic!("there is nothing to ask"))
            .expect("nothing to do");
        // Only QEMU would hold it now, and what other tests started while it
        // could be inherited, until that ends.
        let deadline = Instant::now() + Duration::from_secs(20);
        while ours.send(b"a frame").is_ok() {
            assert!(Instant::now() < deadline, "somebody holds the other end");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(network.ssh_socket(), None);
        assert_eq!(network.failure(), None);
        network.close();
    }

    #[test]
    fn a_number_that_is_no_descriptor_is_a_usage_error() {
        let mut options = sample();
        options.net_fd = Some(1_000_000);
        let error = check(&options, &Programs::default()).expect_err("no descriptor");
        assert_eq!(error.code, 2);
    }

    #[test]
    fn the_forwarded_port_is_found_among_other_lines() {
        let guest = Ipv4Addr::new(192, 168, 64, 200);
        assert_eq!(
            forwarded_port(&table("192.168.64.200", 36547), guest),
            Some(36547)
        );
        for answer in [
            "",
            "Hub -1 (net0):\r\n",
            &table("192.168.64.201", 36547),
            &table("192.168.64.200", 0),
            &table("192.168.64.200", 1).replace("HOST_FORWARD", "SYN_SENT"),
            &table("192.168.64.200", 1).replace(" 22 ", " 80 "),
            "TCP[HOST_FORWARD] 10",
            "TCP[HOST_FORWARD] 10 127.0.0.1 99999 192.168.64.200 22 0 0",
        ] {
            assert_eq!(forwarded_port(answer, guest), None, "{answer:?}");
        }
    }
}
