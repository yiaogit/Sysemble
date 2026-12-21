//! Named networks for test targets: a bridge, a probe namespace, and taps.
//!
//! Only `ip` and `tc` are run; everything else is done here. The state file
//! records the subnet so a later `net up` can refuse a different one.

use std::ffi::OsString;
use std::fs;
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::exit;

const NET_DIR: &str = "/var/tmp/sysemble-net";
const MAX_ID: u64 = 4;

#[derive(Debug)]
struct NetError {
    code: &'static str,
    message: String,
}

impl NetError {
    fn usage(message: impl Into<String>) -> NetError {
        NetError {
            code: "usage",
            message: message.into(),
        }
    }
    fn invalid(message: impl Into<String>) -> NetError {
        NetError {
            code: "invalid",
            message: message.into(),
        }
    }
    fn not_found(message: impl Into<String>) -> NetError {
        NetError {
            code: "not_found",
            message: message.into(),
        }
    }
    fn running(message: impl Into<String>) -> NetError {
        NetError {
            code: "running",
            message: message.into(),
        }
    }
    fn internal(message: impl Into<String>) -> NetError {
        NetError {
            code: "internal",
            message: message.into(),
        }
    }
    fn exit_code(&self) -> u8 {
        match self.code {
            "usage" => exit::TARGET_USAGE,
            "invalid" => exit::TARGET_INVALID,
            "not_found" => exit::TARGET_NOT_FOUND,
            "running" => exit::TARGET_RUNNING,
            "unsupported" => exit::TARGET_UNSUPPORTED,
            _ => exit::TARGET_INTERNAL,
        }
    }
    fn print(&self) -> u8 {
        println!(
            "{}",
            json!({"error": {"code": self.code, "message": self.message}})
        );
        self.exit_code()
    }
}

#[derive(Debug, Clone)]
pub struct TapSpec {
    pub tap: String,
    pub bridge: String,
    pub ifb: String,
}

#[derive(Debug)]
pub enum TapError {
    Invalid(String),
    Failed(String),
}

pub fn main(args: Vec<OsString>) -> u8 {
    crate::target::cli::announce_test_hooks();
    let result = match args.first().and_then(|arg| arg.to_str()) {
        Some("up") => up(&args[1..]).map(|value| {
            println!("{value}");
            exit::OK
        }),
        Some("down") => down(&args[1..]).map(|value| {
            println!("{value}");
            exit::OK
        }),
        Some("probe") => probe(&args[1..]).map(|value| {
            println!("{value}");
            exit::OK
        }),
        Some("probe-connect") => probe_connect(&args[1..]).map(|value| {
            println!("{value}");
            exit::OK
        }),
        Some("disable-ipv6") => disable_ipv6_command(&args[1..]).map(|()| exit::OK),
        Some(other) => Err(NetError::usage(format!("unknown net subcommand: {other}"))),
        None => Err(NetError::usage("missing net subcommand")),
    };
    match result {
        Ok(code) => code,
        Err(error) => error.print(),
    }
}

fn up(args: &[OsString]) -> Result<Value, NetError> {
    let parsed = parse_options(args, &["--id", "--subnet", "--attach"])?;
    let id = parse_id(parsed.id)?;
    let subnet = parse_subnet(parsed.subnet.as_deref())?;
    let ns = format!("sxns-{id}");
    let bridge = format!("sxb-{id}");
    let probe_link = format!("sxp-{id}");
    let ns_link = format!("sxq-{id}");
    let probe_addr = subnet.highest_host().saturating_sub(1);
    let workspace_addr = subnet.highest_host();

    let state_path = state_path(id);
    if let Some(existing) = read_state(&state_path)? {
        let old = existing
            .get("subnet")
            .and_then(Value::as_str)
            .ok_or_else(|| NetError::internal("network state has no subnet"))?;
        if old != parsed.subnet.as_deref().unwrap_or("") {
            return Err(NetError::invalid(format!(
                "network {id} already has subnet {old}"
            )));
        }
    }
    let forwarding = std::env::var("SYSEMBLE_TARGET_IP_FORWARD")
        .ok()
        .or_else(|| fs::read_to_string("/proc/sys/net/ipv4/ip_forward").ok())
        .ok_or_else(|| NetError::internal("cannot read ip_forward"))?;
    if forwarding.trim() != "0" {
        return Err(NetError::invalid(
            "net.ipv4.ip_forward is not 0; a network must not be forwarded",
        ));
    }
    ensure_modules();

    let mut created = Vec::new();
    if !link_exists(&bridge)? {
        ip(["link", "add", &bridge, "type", "bridge"])?;
        ip(["link", "set", &bridge, "up"])?;
        created.push("bridge");
    } else {
        ip(["link", "set", &bridge, "up"])?;
    }
    set_disable_ipv6_host(&bridge)?;
    let addresses = bridge_addresses(&bridge)?;
    let workspace = if parsed.attach {
        if !addresses.contains(&Ipv4Addr::from(workspace_addr)) {
            ip([
                "addr",
                "add",
                &format!("{}/{}", Ipv4Addr::from(workspace_addr), subnet.prefix),
                "dev",
                &bridge,
            ])?;
            created.push("workspace");
        }
        Some(Ipv4Addr::from(workspace_addr).to_string())
    } else {
        for address in addresses {
            ip([
                "addr",
                "del",
                &format!("{address}/{}", subnet.prefix),
                "dev",
                &bridge,
            ])?;
        }
        None
    };

    let namespace_existed = netns_exists(&ns)?;
    if !namespace_existed {
        ip(["netns", "add", &ns])?;
    }
    let probe_existed = link_exists(&probe_link)?;
    if !probe_existed {
        ip([
            "link",
            "add",
            &probe_link,
            "type",
            "veth",
            "peer",
            "name",
            &ns_link,
        ])?;
        ip(["link", "set", &ns_link, "netns", &ns])?;
    }
    if !namespace_existed || !probe_existed {
        created.push("probe");
    }
    ip(["link", "set", &probe_link, "master", &bridge])?;
    ip(["link", "set", &probe_link, "up"])?;
    set_disable_ipv6_host(&probe_link)?;
    let ns_addresses = netns_addresses(&ns, &ns_link)?;
    if !ns_addresses.contains(&Ipv4Addr::from(probe_addr)) {
        netns_ip(
            &ns,
            "addr",
            &[
                "add",
                &format!("{}/{}", Ipv4Addr::from(probe_addr), subnet.prefix),
                "dev",
                &ns_link,
            ],
        )?;
    }
    netns_disable_ipv6(&ns, &ns_link)?;
    netns_ip(&ns, "link", &["set", &ns_link, "up"])?;
    netns_ip(&ns, "link", &["set", "lo", "up"])?;

    write_state(
        &state_path,
        &json!({"version": 1, "id": id, "subnet": parsed.subnet, "attach": parsed.attach}),
    )?;
    let created: Vec<Value> = created.iter().map(|item| json!(item)).collect();
    Ok(json!({
        "bridge": bridge,
        "probe": Ipv4Addr::from(probe_addr).to_string(),
        "workspace": workspace,
        "created": created,
    }))
}

fn down(args: &[OsString]) -> Result<Value, NetError> {
    let parsed = parse_options(args, &["--id"])?;
    let id = parse_id(parsed.id)?;
    let bridge = format!("sxb-{id}");
    let ns = format!("sxns-{id}");
    let probe_link = format!("sxp-{id}");
    if link_exists(&bridge)? {
        let ports = run_ip(["link", "show", "master", &bridge]).map_err(NetError::internal)?;
        let attached = ports.lines().any(|line| {
            let mut fields = line.split_whitespace();
            let Some(index) = fields.next() else {
                return false;
            };
            let Some(name) = fields.next() else {
                return false;
            };
            // A veth end is listed as `sxp-<n>@if<k>:`: the name is what
            // comes before the `@`.
            let name = name.trim_end_matches(':');
            let name = name.split('@').next().unwrap_or(name);
            index.trim_end_matches(':').parse::<u32>().is_ok() && name != probe_link
        });
        if attached {
            return Err(NetError::running(format!(
                "network {id} still has a tap attached"
            )));
        }
    }
    let _ = ip(["netns", "del", &ns]);
    let _ = ip(["link", "del", &probe_link]);
    let _ = ip(["link", "del", &bridge]);
    let _ = fs::remove_file(state_path(id));
    Ok(json!({"id": id, "removed": true}))
}

fn probe(args: &[OsString]) -> Result<Value, NetError> {
    let parsed = parse_options(args, &["--id", "--address", "--port", "--timeout-ms"])?;
    let id = parse_id(parsed.id)?;
    let ns = format!("sxns-{id}");
    if !netns_exists(&ns)? {
        return Err(NetError::not_found(format!(
            "network namespace {ns} does not exist"
        )));
    }
    let address = parsed
        .address
        .as_deref()
        .ok_or_else(|| NetError::usage("--address is required"))?;
    let port = parse_port(parsed.port.as_deref())?;
    let timeout = parse_timeout(parsed.timeout_ms.as_deref())?;
    let exe = std::env::current_exe()
        .map_err(|error| NetError::internal(format!("cannot find this executable: {error}")))?;
    let output = command_output(
        &ip_program()?,
        [
            "netns",
            "exec",
            &ns,
            exe.to_string_lossy().as_ref(),
            "net",
            "probe-connect",
            "--address",
            address,
            "--port",
            &port.to_string(),
            "--timeout-ms",
            &timeout.to_string(),
        ],
    )?;
    let value: Value = serde_json::from_slice(output.as_bytes())
        .map_err(|_| NetError::internal("probe-connect returned invalid JSON"))?;
    match value.get("outcome").and_then(Value::as_str) {
        Some("open" | "refused" | "timeout" | "unreachable") => Ok(value),
        _ => Err(NetError::internal(
            "probe-connect returned an unknown outcome",
        )),
    }
}

fn probe_connect(args: &[OsString]) -> Result<Value, NetError> {
    let parsed = parse_options(args, &["--address", "--port", "--timeout-ms"])?;
    let address = parsed
        .address
        .as_deref()
        .ok_or_else(|| NetError::usage("--address is required"))?;
    let ip: Ipv4Addr = address
        .parse()
        .map_err(|_| NetError::usage("--address must be an IPv4 address"))?;
    let port = parse_port(parsed.port.as_deref())?;
    let timeout = parse_timeout(parsed.timeout_ms.as_deref())?;
    let started = Instant::now();
    let outcome = match TcpStream::connect_timeout(
        &SocketAddr::from((ip, port)),
        Duration::from_millis(timeout),
    ) {
        Ok(stream) => {
            drop(stream);
            "open"
        }
        Err(error) => match error.kind() {
            std::io::ErrorKind::ConnectionRefused => "refused",
            std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock => "timeout",
            std::io::ErrorKind::NetworkUnreachable
            | std::io::ErrorKind::HostUnreachable
            | std::io::ErrorKind::AddrNotAvailable => "unreachable",
            _ => "unreachable",
        },
    };
    Ok(json!({"outcome": outcome, "elapsed_ms": started.elapsed().as_millis() as u64}))
}

fn disable_ipv6_command(args: &[OsString]) -> Result<(), NetError> {
    let parsed = parse_options(args, &["--iface"])?;
    let iface = parsed
        .iface
        .as_deref()
        .ok_or_else(|| NetError::usage("--iface is required"))?;
    set_disable_ipv6_host(iface)
}

#[derive(Default)]
struct Options {
    id: Option<String>,
    subnet: Option<String>,
    attach: bool,
    address: Option<String>,
    port: Option<String>,
    timeout_ms: Option<String>,
    iface: Option<String>,
}

fn parse_options(args: &[OsString], allowed: &[&str]) -> Result<Options, NetError> {
    let mut parsed = Options::default();
    let mut index = 0;
    while index < args.len() {
        let name = args[index]
            .to_str()
            .ok_or_else(|| NetError::usage("arguments must be valid UTF-8"))?;
        if name == "--attach" {
            if !allowed.contains(&"--attach") {
                return Err(NetError::usage(format!("unexpected option: {name}")));
            }
            parsed.attach = true;
            index += 1;
            continue;
        }
        if !allowed.contains(&name) {
            return Err(NetError::usage(format!("unexpected option: {name}")));
        }
        let value = args
            .get(index + 1)
            .and_then(|value| value.to_str())
            .ok_or_else(|| NetError::usage(format!("{name} requires a value")))?;
        match name {
            "--id" => parsed.id = Some(value.to_string()),
            "--subnet" => parsed.subnet = Some(value.to_string()),
            "--address" => parsed.address = Some(value.to_string()),
            "--port" => parsed.port = Some(value.to_string()),
            "--timeout-ms" => parsed.timeout_ms = Some(value.to_string()),
            "--iface" => parsed.iface = Some(value.to_string()),
            _ => return Err(NetError::usage(format!("unexpected option: {name}"))),
        }
        index += 2;
    }
    Ok(parsed)
}

fn parse_id(value: Option<String>) -> Result<u64, NetError> {
    let value = value.ok_or_else(|| NetError::usage("--id is required"))?;
    let id = value
        .parse::<u64>()
        .map_err(|_| NetError::usage("--id must be an integer"))?;
    if !(1..=MAX_ID).contains(&id) {
        return Err(NetError::usage(format!(
            "--id must be between 1 and {MAX_ID}"
        )));
    }
    Ok(id)
}

fn parse_port(value: Option<&str>) -> Result<u16, NetError> {
    let value = value.ok_or_else(|| NetError::usage("--port is required"))?;
    let port = value
        .parse::<u16>()
        .map_err(|_| NetError::usage("--port must be an integer"))?;
    if port == 0 {
        return Err(NetError::usage("--port must be between 1 and 65535"));
    }
    Ok(port)
}

fn parse_timeout(value: Option<&str>) -> Result<u64, NetError> {
    let value = value.ok_or_else(|| NetError::usage("--timeout-ms is required"))?;
    let timeout = value
        .parse::<u64>()
        .map_err(|_| NetError::usage("--timeout-ms must be an integer"))?;
    if !(1..=60_000).contains(&timeout) {
        return Err(NetError::usage("--timeout-ms must be between 1 and 60000"));
    }
    Ok(timeout)
}

#[derive(Clone, Copy)]
struct Subnet {
    network: u32,
    prefix: u32,
}

impl Subnet {
    fn highest_host(self) -> u32 {
        let mask = if self.prefix == 0 {
            0
        } else {
            u32::MAX << (32 - self.prefix)
        };
        (self.network | !mask).saturating_sub(1)
    }
}

fn parse_subnet(value: Option<&str>) -> Result<Subnet, NetError> {
    let value = value.ok_or_else(|| NetError::usage("--subnet is required"))?;
    let (address, prefix) = value
        .split_once('/')
        .ok_or_else(|| NetError::usage("--subnet must be a CIDR"))?;
    let address: Ipv4Addr = address
        .parse()
        .map_err(|_| NetError::usage("--subnet must name an IPv4 network"))?;
    let prefix: u32 = prefix
        .parse()
        .map_err(|_| NetError::usage("--subnet prefix must be an integer"))?;
    if !(16..=29).contains(&prefix) {
        return Err(NetError::usage("--subnet prefix must be between 16 and 29"));
    }
    let mask = u32::MAX << (32 - prefix);
    let network = u32::from(address) & mask;
    Ok(Subnet { network, prefix })
}

fn state_path(id: u64) -> PathBuf {
    let dir = std::env::var_os("SYSEMBLE_TARGET_NET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(NET_DIR));
    dir.join(format!("{id}.json"))
}

fn read_state(path: &Path) -> Result<Option<Value>, NetError> {
    match fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map(Some)
            .map_err(|_| NetError::internal("network state is not valid JSON")),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(NetError::internal(format!(
            "cannot read network state: {error}"
        ))),
    }
}

fn write_state(path: &Path, value: &Value) -> Result<(), NetError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| NetError::internal(format!("cannot create network state: {error}")))?;
    }
    let temporary = path.with_extension("tmp");
    let bytes = serde_json::to_vec(value)
        .map_err(|error| NetError::internal(format!("cannot encode network state: {error}")))?;
    let written = (|| -> std::io::Result<()> {
        fs::write(&temporary, bytes)?;
        fs::rename(&temporary, path)
    })();
    if written.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    written.map_err(|error| NetError::internal(format!("cannot write network state: {error}")))
}

fn ip_program() -> Result<PathBuf, NetError> {
    if let Some(value) = std::env::var_os("SYSEMBLE_TARGET_IP") {
        return Ok(PathBuf::from(value));
    }
    find_program("ip").ok_or_else(|| NetError::internal("ip was not found in PATH"))
}

fn tc_program() -> Result<PathBuf, NetError> {
    if let Some(value) = std::env::var_os("SYSEMBLE_TARGET_TC") {
        return Ok(PathBuf::from(value));
    }
    find_program("tc").ok_or_else(|| NetError::internal("tc was not found in PATH"))
}

fn find_program(name: &str) -> Option<PathBuf> {
    let mut directories: Vec<PathBuf> =
        std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).collect();
    directories.extend([PathBuf::from("/usr/sbin"), PathBuf::from("/sbin")]);
    for directory in directories {
        let candidate = directory.join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

fn ip<I, S>(args: I) -> Result<String, NetError>
where
    I: IntoIterator<Item = S>,
    S: AsRef<std::ffi::OsStr>,
{
    let program = ip_program()?;
    command_checked(&program, args)
}

fn tc<I, S>(args: I) -> Result<String, String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<std::ffi::OsStr>,
{
    let program = tc_program().map_err(|error| error.message)?;
    command_output(&program, args).map_err(|error| error.message)
}

fn command_checked<I, S>(program: &Path, args: I) -> Result<String, NetError>
where
    I: IntoIterator<Item = S>,
    S: AsRef<std::ffi::OsStr>,
{
    command_output(program, args)
}

fn command_output<I, S>(program: &Path, args: I) -> Result<String, NetError>
where
    I: IntoIterator<Item = S>,
    S: AsRef<std::ffi::OsStr>,
{
    let output = Command::new(program).args(args).output().map_err(|error| {
        NetError::internal(format!("cannot run {}: {error}", program.display()))
    })?;
    if !output.status.success() {
        return Err(NetError::internal(format!(
            "{} failed: {}",
            program.display(),
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn link_exists(name: &str) -> Result<bool, NetError> {
    let output = Command::new(ip_program()?)
        .args(["link", "show", name])
        .output()
        .map_err(|error| NetError::internal(format!("cannot run ip: {error}")))?;
    Ok(output.status.success())
}

fn netns_exists(name: &str) -> Result<bool, NetError> {
    let text = ip(["netns", "list"])?;
    Ok(text
        .lines()
        .any(|line| line.split_whitespace().next() == Some(name)))
}

fn bridge_addresses(bridge: &str) -> Result<Vec<Ipv4Addr>, NetError> {
    let text = ip(["-4", "-o", "addr", "show", "dev", bridge])?;
    let mut result = Vec::new();
    for line in text.lines() {
        for part in line.split_whitespace() {
            if let Some((address, _)) = part.split_once('/') {
                if let Ok(address) = address.parse::<Ipv4Addr>() {
                    result.push(address);
                }
            }
        }
    }
    Ok(result)
}

fn netns_addresses(ns: &str, link: &str) -> Result<Vec<Ipv4Addr>, NetError> {
    let text = netns_ip(ns, "-o", &["addr", "show", "dev", link])?;
    let mut result = Vec::new();
    for line in text.lines() {
        for part in line.split_whitespace() {
            if let Some((address, _)) = part.split_once('/') {
                if let Ok(address) = address.parse::<Ipv4Addr>() {
                    result.push(address);
                }
            }
        }
    }
    Ok(result)
}

fn netns_ip(ns: &str, first: &str, rest: &[&str]) -> Result<String, NetError> {
    let program = ip_program()?;
    let mut args = vec![
        "netns".to_string(),
        "exec".to_string(),
        ns.to_string(),
        program.to_string_lossy().into_owned(),
    ];
    if !first.is_empty() {
        args.push(first.to_string());
    }
    args.extend(rest.iter().map(|value| (*value).to_string()));
    command_output(&program, args)
}

fn netns_disable_ipv6(ns: &str, link: &str) -> Result<(), NetError> {
    let exe = std::env::current_exe()
        .map_err(|error| NetError::internal(format!("cannot find this executable: {error}")))?;
    let output = Command::new(ip_program()?)
        .args([
            "netns",
            "exec",
            ns,
            exe.to_string_lossy().as_ref(),
            "net",
            "disable-ipv6",
            "--iface",
            link,
        ])
        .output()
        .map_err(|error| NetError::internal(format!("cannot disable IPv6 in {ns}: {error}")))?;
    if output.status.success() {
        Ok(())
    } else {
        Err(NetError::internal(format!(
            "cannot disable IPv6 in {ns}: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )))
    }
}

fn set_disable_ipv6_host(link: &str) -> Result<(), NetError> {
    let path = format!("/proc/sys/net/ipv6/conf/{link}/disable_ipv6");
    match fs::write(&path, b"1\n") {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(NetError::internal(format!(
            "cannot disable IPv6 on {link}: {error}"
        ))),
    }
}

fn ensure_modules() {
    for module in ["bridge", "tun", "sch_netem", "ifb", "veth"] {
        if !Path::new("/sys/module").join(module).exists() {
            let _ = Command::new("modprobe")
                .arg(module)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
    }
}

/// Create the taps for a target before its watcher is forked.
pub fn create_target_taps(specs: &[TapSpec]) -> Result<(), TapError> {
    let mut created = Vec::new();
    for spec in specs {
        if !link_exists(&spec.bridge).map_err(|error| TapError::Failed(error.message))? {
            return Err(TapError::Invalid(format!(
                "network bridge {} is not up; run `net up` first",
                spec.bridge
            )));
        }
        if link_exists(&spec.tap).map_err(|error| TapError::Failed(error.message))? {
            let _ = ip(["link", "del", &spec.tap]);
        }
        if let Err(error) = (|| -> Result<(), NetError> {
            ip(["tuntap", "add", "dev", &spec.tap, "mode", "tap"])?;
            ip(["link", "set", &spec.tap, "master", &spec.bridge])?;
            set_disable_ipv6_host(&spec.tap)?;
            ip(["link", "set", &spec.tap, "up"])?;
            Ok(())
        })() {
            delete_target_taps(specs);
            return Err(TapError::Failed(error.message));
        }
        created.push(spec.tap.clone());
    }
    let _ = created;
    Ok(())
}

/// Remove the taps and their ifb devices; already absent is success.
pub fn delete_target_taps(specs: &[TapSpec]) {
    for spec in specs {
        let _ = ip(["link", "del", &spec.tap]);
        let _ = ip(["link", "del", &spec.ifb]);
    }
}

pub fn ifb_name(tap: &str, index: usize) -> String {
    if let Some(rest) = tap.strip_prefix("sxt-") {
        if let Some((machine, nic)) = rest.split_once('-') {
            return format!("sxf-{machine}-{nic}");
        }
    }
    format!("sxf-0-{index}")
}

pub fn run_ip<I, S>(args: I) -> Result<String, String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<std::ffi::OsStr>,
{
    ip_program()
        .map_err(|error| error.message)
        .and_then(|program| command_output(&program, args).map_err(|error| error.message))
}

pub fn run_tc<I, S>(args: I) -> Result<String, String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<std::ffi::OsStr>,
{
    tc(args)
}

/// Remove the taps a running target owns and its `links.json`, from the
/// `nics` array recorded in `state.json`.
pub fn cleanup_from_state(state_dir: &Path, state: &Value) {
    let mut specs = Vec::new();
    if let Some(nics) = state.get("nics").and_then(Value::as_array) {
        for (index, nic) in nics.iter().enumerate() {
            let tap = nic.get("tap").and_then(Value::as_str).unwrap_or("");
            let bridge = nic.get("bridge").and_then(Value::as_str).unwrap_or("");
            let ifb = nic
                .get("ifb")
                .and_then(Value::as_str)
                .map(str::to_string)
                .unwrap_or_else(|| ifb_name(tap, index + 1));
            if !tap.is_empty() {
                specs.push(TapSpec {
                    tap: tap.to_string(),
                    bridge: bridge.to_string(),
                    ifb,
                });
            }
        }
    }
    if !specs.is_empty() {
        delete_target_taps(&specs);
    }
    let _ = fs::remove_file(state_dir.join("links.json"));
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let path =
                std::env::temp_dir().join(format!("sysemble-net-{}-{tag}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_failed_state_write_leaves_no_temporary_file() {
        let dir = TempDir::new("write-temp");
        let target = dir.0.join("state.json");
        let temporary = target.with_extension("tmp");
        let value = json!({"id": 1});

        fs::create_dir(&temporary).unwrap();
        assert!(write_state(&target, &value).is_err());
        assert!(temporary.is_dir(), "the pre-existing blocker was removed");
        assert!(!target.exists());

        fs::remove_dir(&temporary).unwrap();
        fs::create_dir(&target).unwrap();
        assert!(write_state(&target, &value).is_err());
        assert!(target.is_dir());
        assert!(!temporary.exists(), "temporary state file was left behind");
        let names: Vec<String> = fs::read_dir(&dir.0)
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.ends_with(".tmp"))
            .collect();
        assert!(names.is_empty(), "temporary files left: {names:?}");

        fs::remove_dir(&target).unwrap();
        write_state(&target, &value).unwrap();
        assert_eq!(
            serde_json::from_slice::<Value>(&fs::read(&target).unwrap()).unwrap(),
            value
        );
        assert!(!temporary.exists());
    }
}
