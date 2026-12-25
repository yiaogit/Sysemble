//! Address leases (contract K6).

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use sysemble_api::{ApiError, ErrorCode};

use super::record::write_json_atomic;

/// The host bridge's IPv4 network, as seen by the runtime.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HostNetwork {
    pub network: Ipv4Addr,
    pub prefix: u8,
    pub gateway: Ipv4Addr,
}

impl Default for HostNetwork {
    fn default() -> Self {
        Self {
            network: Ipv4Addr::new(192, 168, 64, 0),
            prefix: 24,
            gateway: Ipv4Addr::new(192, 168, 64, 1),
        }
    }
}

impl HostNetwork {
    pub fn from_env() -> Self {
        let detected = sysemble_env::guest_network();
        let network = detected.network();
        let prefix = detected.prefix();
        let gateway = Ipv4Addr::from(u32::from(network) + 1);
        Self {
            network,
            prefix,
            gateway,
        }
    }

    /// `.200`–`.249`, as required by K6.
    pub fn candidates(&self) -> impl Iterator<Item = Ipv4Addr> + '_ {
        let base = u32::from(self.network);
        (200..=249).map(move |offset| Ipv4Addr::from(base + offset))
    }

    pub fn net_line(&self, address: Ipv4Addr) -> String {
        format!(
            "address={}/{}\ngateway={}\ndns={}\n",
            address, self.prefix, self.gateway, self.gateway
        )
    }
}

/// Whether an address already has a host answering on port 22.
pub trait AddressProbe: Send + Sync + 'static {
    fn is_claimed(&self, address: Ipv4Addr) -> bool;
}

/// Real probe: one `ping` (1 s) or a TCP connect to port 22, whichever says
/// the address is alive first.
pub struct TcpAddressProbe {
    /// Port used by the TCP half of the probe.
    pub port: u16,
}

impl Default for TcpAddressProbe {
    fn default() -> Self {
        Self { port: 22 }
    }
}

impl TcpAddressProbe {
    pub fn with_port(port: u16) -> Self {
        Self { port }
    }
}

impl AddressProbe for TcpAddressProbe {
    fn is_claimed(&self, address: Ipv4Addr) -> bool {
        ping_succeeds(address) || port_open(address, self.port)
    }
}

pub fn port_open(address: Ipv4Addr, port: u16) -> bool {
    let socket = SocketAddr::new(IpAddr::V4(address), port);
    TcpStream::connect_timeout(&socket, Duration::from_millis(250)).is_ok()
}

pub fn ping_succeeds(address: Ipv4Addr) -> bool {
    let mut command = std::process::Command::new("ping");
    command.arg("-c").arg("1");
    #[cfg(target_os = "macos")]
    command.arg("-W").arg("1000");
    #[cfg(not(target_os = "macos"))]
    command.arg("-W").arg("1");
    command
        .arg(address.to_string())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

/// A probe that never claims anything (tests and hosts without a bridge).
pub struct NoAddressProbe;

impl AddressProbe for NoAddressProbe {
    fn is_claimed(&self, _address: Ipv4Addr) -> bool {
        false
    }
}

/// The probe for this host. On Linux every VM has a user-mode network of its
/// own, so nothing else can hold a guest's address, and a probe would send
/// packets into the user's real network if that is 192.168.64.0/24 too.
pub fn default_probe() -> Arc<dyn AddressProbe> {
    if cfg!(target_os = "linux") {
        Arc::new(NoAddressProbe)
    } else {
        Arc::new(TcpAddressProbe::default())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct LeaseFile {
    #[serde(default)]
    pub subnet: String,
    #[serde(default)]
    pub gateway: String,
    #[serde(default)]
    pub leases: BTreeMap<String, String>,
    /// Last allocated candidate; the next allocation starts after it (K16).
    #[serde(default)]
    pub cursor: Option<String>,
}

/// The persisted id → address table in `net/leases.json`.
pub struct LeaseTable {
    path: PathBuf,
    network: HostNetwork,
    leases: Mutex<BTreeMap<String, Ipv4Addr>>,
    cursor: Mutex<Option<Ipv4Addr>>,
}

impl LeaseTable {
    pub fn open(home: &Path, network: HostNetwork) -> io::Result<Self> {
        let path = home.join("net").join("leases.json");
        let (leases, cursor) = match fs::read(&path) {
            Ok(bytes) => {
                let file: LeaseFile = serde_json::from_slice(&bytes)
                    .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
                (
                    file.leases
                        .into_iter()
                        .filter_map(|(id, address)| {
                            address.parse().ok().map(|address| (id, address))
                        })
                        .collect(),
                    file.cursor.and_then(|cursor| cursor.parse().ok()),
                )
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => (BTreeMap::new(), None),
            Err(error) => return Err(error),
        };
        Ok(Self {
            path,
            network,
            leases: Mutex::new(leases),
            cursor: Mutex::new(cursor),
        })
    }

    pub fn network(&self) -> HostNetwork {
        self.network
    }

    /// Existing lease, or the first free candidate. K6 says a workspace keeps
    /// its address across stops, so an existing lease is returned unchanged.
    pub fn allocate(&self, id: &str, probe: &dyn AddressProbe) -> Result<Ipv4Addr, ApiError> {
        let mut leases = self
            .leases
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(address) = leases.get(id) {
            return Ok(*address);
        }
        let used: Vec<Ipv4Addr> = leases.values().copied().collect();
        let candidates: Vec<Ipv4Addr> = self.network.candidates().collect();
        let start = {
            let cursor = *self.cursor.lock().unwrap_or_else(|p| p.into_inner());
            cursor
                .and_then(|cursor| candidates.iter().position(|candidate| *candidate == cursor))
                .map(|position| position + 1)
                .unwrap_or(0)
        };
        for offset in 0..candidates.len() {
            let candidate = candidates[(start + offset) % candidates.len()];
            if used.contains(&candidate) || probe.is_claimed(candidate) {
                continue;
            }
            leases.insert(id.to_string(), candidate);
            *self.cursor.lock().unwrap_or_else(|p| p.into_inner()) = Some(candidate);
            self.persist(&leases).map_err(|error| {
                ApiError::internal(format!("cannot write net/leases.json: {error}"))
            })?;
            return Ok(candidate);
        }
        Err(ApiError::new(
            ErrorCode::SysembleBudgetExceeded,
            "no free address left in the .200–.249 range",
        )
        .with_next("stop or remove an unused workspace, then retry"))
    }

    pub fn release(&self, id: &str) -> Result<(), ApiError> {
        self.remove_many(&[id.to_string()]).map(|_| ())
    }

    /// Remove several leases transactionally. The in-memory map is updated
    /// only after the new file has been written, so an error cannot make a
    /// later allocation use a lease that is absent on disk.
    pub fn remove_many(&self, ids: &[String]) -> Result<usize, ApiError> {
        let mut leases = self
            .leases
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut next = leases.clone();
        let mut removed = 0;
        for id in ids {
            if next.remove(id).is_some() {
                removed += 1;
            }
        }
        if removed == 0 {
            return Ok(0);
        }
        self.persist(&next).map_err(|error| {
            ApiError::internal(format!("cannot write net/leases.json: {error}"))
        })?;
        *leases = next;
        Ok(removed)
    }

    fn persist(&self, leases: &BTreeMap<String, Ipv4Addr>) -> io::Result<()> {
        let file = LeaseFile {
            subnet: format!("{}/{}", self.network.network, self.network.prefix),
            gateway: self.network.gateway.to_string(),
            leases: leases
                .iter()
                .map(|(id, address)| (id.clone(), address.to_string()))
                .collect(),
            cursor: self
                .cursor
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .map(|address| address.to_string()),
        };
        write_json_atomic(&self.path, &file)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    struct TempDir(PathBuf);
    impl TempDir {
        fn new(tag: &str) -> Self {
            static N: AtomicU64 = AtomicU64::new(0);
            let path = std::env::temp_dir().join(format!(
                "sysemble-lease-{}-{}-{tag}",
                std::process::id(),
                N.fetch_add(1, Ordering::SeqCst)
            ));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
        fn path(&self) -> &Path {
            &self.0
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    struct ClaimAll;
    impl AddressProbe for ClaimAll {
        fn is_claimed(&self, _address: Ipv4Addr) -> bool {
            true
        }
    }

    #[test]
    fn probe_skips_claimed_addresses_and_exhaustion_is_reported() {
        let dir = TempDir::new("exhaust");
        let table = LeaseTable::open(dir.path(), HostNetwork::default()).unwrap();
        for index in 0..50 {
            table
                .allocate(&format!("env-{index}"), &NoAddressProbe)
                .unwrap();
        }
        let exhausted = table.allocate("env-51", &NoAddressProbe).unwrap_err();
        assert_eq!(
            exhausted.code,
            sysemble_api::ErrorCode::SysembleBudgetExceeded
        );
        assert!(exhausted.message.contains("no free address"));
        let blocked = table.allocate("probe", &ClaimAll).unwrap_err();
        assert_eq!(
            blocked.code,
            sysemble_api::ErrorCode::SysembleBudgetExceeded
        );
    }

    #[test]
    fn address_probe_claims_an_open_port() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        assert!(port_open(Ipv4Addr::new(127, 0, 0, 1), port));
        assert!(!port_open(Ipv4Addr::new(127, 0, 0, 1), 9));
        drop(listener);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn address_probe_claims_when_ping_succeeds() {
        assert!(ping_succeeds(Ipv4Addr::new(127, 0, 0, 1)));
    }

    #[test]
    fn addresses_are_probed_only_where_the_guests_share_a_network() {
        let dir = TempDir::new("default-probe");
        let config = super::super::SupervisorConfig::new(dir.path());
        // The loopback address answers a ping on every host.
        assert_eq!(
            config.probe.is_claimed(Ipv4Addr::LOCALHOST),
            !cfg!(target_os = "linux")
        );
    }

    #[test]
    fn lease_is_reused_and_released() {
        let dir = TempDir::new("reuse");
        let table = LeaseTable::open(dir.path(), HostNetwork::default()).unwrap();
        let first = table.allocate("dev", &NoAddressProbe).unwrap();
        assert_eq!(first, Ipv4Addr::new(192, 168, 64, 200));
        table.release("dev").unwrap();
        let second = table.allocate("dev", &NoAddressProbe).unwrap();
        assert_ne!(
            second, first,
            "a released address must not be reused immediately"
        );
        assert_eq!(second, Ipv4Addr::new(192, 168, 64, 201));
    }
}
