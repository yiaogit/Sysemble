//! What the checker machine of a sealed verdict looks at itself, from
//! outside the machine being judged (docs/design/0035-assert-probe.md): what
//! one TCP port does with a connection, and which ways to log in its SSH
//! service offers. There is no third thing, and no command of a check's
//! author ever runs here.
//!
//! The port question goes to the runtime over a connection of the link; the
//! runtime looks only at ports the check names. The SSH question is asked
//! with the image's own SSH client, without a key, a password or anything to
//! ask for one: it sends the `none` request every client begins with, and
//! the service's refusal names the methods it would take. The client writes
//! its debug log to a file of its own (`-E`), where nothing the service has
//! printed (a banner) can appear, and exactly two kinds of line are read.

use std::fs;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::target::error::Failure;
use crate::target::reach::proxy_command;

/// The first byte on a connection of the link that asks about a port.
const LOOK: u8 = 2;
/// The runtime's answer is one short line.
const ANSWER_MAX: u64 = 4096;
const LOG_MAX: u64 = 256 * 1024;
const LOOK_AGAIN: Duration = Duration::from_millis(50);
const METHODS: &str = "debug1: Authentications that can continue: ";

/// Ask the runtime what `port` of the machine being judged does.
pub fn tcp(mut link: TcpStream, port: u16, timeout: Duration) -> Result<Value, Failure> {
    let failed =
        |error: std::io::Error| Failure::internal(format!("the runtime cannot be asked: {error}"));
    let [high, low] = port.to_be_bytes();
    link.set_read_timeout(Some(timeout)).map_err(failed)?;
    link.write_all(&[LOOK, high, low]).map_err(failed)?;
    let mut said = String::new();
    link.take(ANSWER_MAX)
        .read_to_string(&mut said)
        .map_err(failed)?;
    let answer: Value = serde_json::from_str(said.trim_end())
        .map_err(|_| Failure::internal("the runtime said nothing about the port"))?;
    if answer["seen"] == "not_named" {
        return Err(Failure::internal(format!(
            "port {port} is not one the check names, so it was not looked at"
        )));
    }
    Ok(answer)
}

/// What an SSH client's debug log says of the ways to log in.
#[derive(Debug, PartialEq, Eq)]
enum Logins {
    /// The service's answer to `none`.
    Offered(Vec<String>),
    /// `none` was enough.
    LetIn,
}

/// Read the client's log. `None`: it does not say, or says it twice and
/// differently.
fn logins_in(log: &str) -> Option<Logins> {
    let mut found: Option<Logins> = None;
    // A line still being written is not read.
    for line in log
        .split_inclusive('\n')
        .filter(|line| line.ends_with('\n'))
    {
        let line = line.trim_end_matches(['\r', '\n']);
        let let_in = line == "debug1: Authentication succeeded (none)."
            || (line.starts_with("Authenticated to ") && line.ends_with(" using \"none\"."));
        let one = if let_in {
            Logins::LetIn
        } else if let Some(names) = line.strip_prefix(METHODS) {
            let names: Vec<String> = names.split(',').map(str::to_string).collect();
            let plain = |name: &String| {
                (1..=64).contains(&name.len()) && name.bytes().all(|byte| byte.is_ascii_graphic())
            };
            if names.len() > 32 || !names.iter().all(plain) {
                return None;
            }
            Logins::Offered(names)
        } else {
            continue;
        };
        match &found {
            Some(first) if *first != one => return None,
            _ => found = Some(one),
        }
    }
    found
}

/// The arguments of the client: no configuration, no key, no agent, nothing
/// that asks, no command and no session. Only `none` is tried.
fn arguments(proxy: &str, known_hosts: &Path, log: &Path, user: &str) -> Vec<String> {
    let mut args: Vec<String> = vec!["-F".into(), "/dev/null".into()];
    args.extend(["-E".into(), log.display().to_string()]);
    for option in [
        "LogLevel=DEBUG1".to_string(),
        "PreferredAuthentications=none".to_string(),
        "PubkeyAuthentication=no".to_string(),
        "PasswordAuthentication=no".to_string(),
        "KbdInteractiveAuthentication=no".to_string(),
        "HostbasedAuthentication=no".to_string(),
        "GSSAPIAuthentication=no".to_string(),
        "IdentitiesOnly=yes".to_string(),
        "IdentityFile=none".to_string(),
        "IdentityAgent=none".to_string(),
        "BatchMode=yes".to_string(),
        "ControlMaster=no".to_string(),
        "ControlPath=none".to_string(),
        // The same pinning as a login's (MP2b contract, item 7).
        "StrictHostKeyChecking=accept-new".to_string(),
        format!("UserKnownHostsFile={}", known_hosts.display()),
        "GlobalKnownHostsFile=/dev/null".to_string(),
        "UpdateHostKeys=no".to_string(),
        "ConnectTimeout=10".to_string(),
        "ConnectionAttempts=1".to_string(),
        "AddressFamily=inet".to_string(),
        "ProxyJump=none".to_string(),
        "PermitLocalCommand=no".to_string(),
        "ForwardAgent=no".to_string(),
        "ForwardX11=no".to_string(),
        "ClearAllForwardings=yes".to_string(),
        "Tunnel=no".to_string(),
        "RequestTTY=no".to_string(),
        format!("ProxyCommand={proxy}"),
    ] {
        args.extend(["-o".into(), option]);
    }
    args.extend([
        "-N".into(),
        "-T".into(),
        "-l".into(),
        user.into(),
        "sysemble-peer".into(),
    ]);
    args
}

struct Client(Child);

impl Drop for Client {
    /// The client and its `ProxyCommand`, whatever became of them.
    fn drop(&mut self) {
        // SAFETY: the group the child was started as the leader of.
        unsafe { libc::kill(-(self.0.id() as libc::pid_t), libc::SIGKILL) };
        let _ = self.0.wait();
    }
}

/// Which ways to log in as `user` the SSH service offers.
pub fn ssh_logins(
    dir: &Path,
    id: u64,
    socket: &str,
    known_hosts: &Path,
    user: &str,
    timeout: Duration,
) -> Result<Value, Failure> {
    let ssh = std::env::var_os("SYSEMBLE_TARGET_SSH")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("ssh"));
    let path = std::env::var_os("PATH")
        .unwrap_or_else(|| "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin".into());
    let log = dir.join(format!("probe-{id}"));
    let _ = fs::remove_file(&log);
    let began = Instant::now();
    let mut client = Command::new(ssh)
        .args(arguments(&proxy_command(socket)?, known_hosts, &log, user))
        .env_clear()
        .env("PATH", path)
        .env("HOME", dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .map(Client)
        .map_err(|error| Failure::internal(format!("cannot run ssh: {error}")))?;
    // It ends by itself when it is refused; let in, it would stay.
    let logins = loop {
        let ended = !matches!(client.0.try_wait(), Ok(None));
        let logins = logins_in(&read_log(&log));
        if logins == Some(Logins::LetIn) || ended || began.elapsed() >= timeout {
            break logins;
        }
        std::thread::sleep(LOOK_AGAIN);
    };
    let elapsed_ms = began.elapsed().as_millis() as u64;
    drop(client);
    let last = read_log(&log)
        .lines()
        .rfind(|line| !line.starts_with("debug") && !line.trim().is_empty())
        .map(|line| line.trim().chars().take(300).collect::<String>())
        .unwrap_or_else(|| "it said nothing more".to_string());
    let _ = fs::remove_file(&log);
    match logins {
        Some(Logins::LetIn) => Ok(json!({"seen": "let_in", "elapsed_ms": elapsed_ms})),
        Some(Logins::Offered(names)) => {
            Ok(json!({"seen": "methods", "offered": names, "elapsed_ms": elapsed_ms}))
        }
        None => Err(Failure::new(
            "unreachable",
            format!("the SSH service did not say which ways to log in it offers: {last}"),
        )),
    }
}

fn read_log(path: &Path) -> String {
    let mut bytes = Vec::new();
    if let Ok(file) = fs::File::open(path) {
        let _ = file.take(LOG_MAX).read_to_end(&mut bytes);
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn offered(names: &[&str]) -> Option<Logins> {
        Some(Logins::Offered(
            names.iter().map(|name| name.to_string()).collect(),
        ))
    }

    #[test]
    fn exactly_the_clients_own_lines_are_read() {
        for (log, expected) in [
            (
                "debug1: Authentications that can continue: publickey,password\r\n",
                offered(&["publickey", "password"]),
            ),
            (
                "OpenSSH_9.2p1\ndebug1: Authentications that can continue: publickey\nx: Permission denied (publickey).\n",
                offered(&["publickey"]),
            ),
            (
                "debug1: Authentication succeeded (none).\r\n",
                Some(Logins::LetIn),
            ),
            (
                "Authenticated to sysemble-peer (via proxy) using \"none\".\r\n",
                Some(Logins::LetIn),
            ),
            // Said twice, the same; and differently.
            (
                "debug1: Authentications that can continue: publickey\ndebug1: Authentications that can continue: publickey\n",
                offered(&["publickey"]),
            ),
            (
                "debug1: Authentications that can continue: publickey\ndebug1: Authentications that can continue: publickey,password\n",
                None,
            ),
            // Half a line, no names, a name that is none, other lines.
            ("debug1: Authentications that can continue: publickey", None),
            ("debug1: Authentications that can continue: \n", None),
            ("debug1: Authentications that can continue: a b\n", None),
            ("debug1: Authentications that can continue: a,,b\n", None),
            (" debug1: Authentications that can continue: publickey\n", None),
            (
                "debug1: Remote software Authentications that can continue: publickey\n",
                None,
            ),
            ("Authenticated to x using \"publickey\".\n", None),
            ("", None),
        ] {
            assert_eq!(logins_in(log), expected, "{log:?}");
        }
    }

    #[test]
    fn nothing_that_could_log_in_is_on_the_clients_command_line() {
        let args = arguments("p", Path::new("/k"), Path::new("/l"), "root");
        for needed in [
            "PreferredAuthentications=none",
            "PubkeyAuthentication=no",
            "PasswordAuthentication=no",
            "KbdInteractiveAuthentication=no",
            "BatchMode=yes",
            "IdentityAgent=none",
            "-N",
        ] {
            assert!(args.iter().any(|arg| arg == needed), "{needed}");
        }
        assert!(!args.iter().any(|arg| arg == "-i"));
        // The host is last: nothing after it is a command to run there.
        assert_eq!(args.last().unwrap(), "sysemble-peer");
    }
}
