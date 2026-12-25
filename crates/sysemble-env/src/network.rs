//! Guest network validation (M0-L11).
//!
//! The guest writes its IPv4 address into the control directory; the host uses
//! it as the SSH target. A compromised or buggy guest could therefore point the
//! host's SSH client at an arbitrary address, so the address must be a plain
//! IPv4 literal inside the host's Virtualization.framework NAT subnet. The
//! default is `192.168.64.0/24`; when `ifconfig` reports a `bridge*` interface
//! with an IPv4 address, that subnet is used instead. On Linux the subnet is
//! always the default: each VM has a user-mode network of its own, and a bridge
//! on the host has nothing to do with it.

use std::net::Ipv4Addr;
use std::str::FromStr;

/// Subnet used by the VZ NAT device when it cannot be detected.
pub const DEFAULT_GUEST_NETWORK: &str = "192.168.64.0/24";

/// A plain IPv4 subnet (`network/prefix`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ipv4Cidr {
    network: Ipv4Addr,
    prefix: u8,
}

impl Ipv4Cidr {
    pub fn new(network: Ipv4Addr, prefix: u8) -> Option<Self> {
        if prefix > 32 {
            return None;
        }
        Some(Self {
            network: Ipv4Addr::from(u32::from(network) & mask(prefix)),
            prefix,
        })
    }

    pub fn network(&self) -> Ipv4Addr {
        self.network
    }

    pub fn prefix(&self) -> u8 {
        self.prefix
    }

    pub fn contains(&self, address: Ipv4Addr) -> bool {
        u32::from(address) & mask(self.prefix) == u32::from(self.network)
    }
}

impl FromStr for Ipv4Cidr {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let Some((address, prefix)) = value.split_once('/') else {
            return Err(format!(
                "`{value}` is not an IPv4 subnet (expected a.b.c.d/N)"
            ));
        };
        let address = Ipv4Addr::from_str(address)
            .map_err(|_| format!("`{address}` is not an IPv4 address"))?;
        let prefix: u8 = prefix
            .parse()
            .map_err(|_| format!("`{prefix}` is not a prefix length"))?;
        if prefix > 32 {
            return Err(format!(
                "`{value}` is not a valid IPv4 subnet (prefix is > 32)"
            ));
        }
        if u32::from(address) & mask(prefix) != u32::from(address) {
            return Err(format!(
                "`{value}` is not a valid IPv4 subnet (host bits are set)"
            ));
        }
        Self::new(address, prefix).ok_or_else(|| format!("`{value}` is not a valid IPv4 subnet"))
    }
}

fn mask(prefix: u8) -> u32 {
    if prefix == 0 {
        0
    } else {
        u32::MAX << (32 - prefix)
    }
}

/// Parse the first `bridge*` interface with an IPv4 address out of `ifconfig`
/// output.
pub fn guest_network_from_ifconfig(text: &str) -> Option<Ipv4Cidr> {
    let mut interface = String::new();
    for line in text.lines() {
        if !line.starts_with(char::is_whitespace) {
            interface = line.split(':').next().unwrap_or("").to_string();
            continue;
        }
        if !interface.starts_with("bridge") {
            continue;
        }
        let fields: Vec<&str> = line.split_whitespace().collect();
        let Some(inet) = fields.iter().position(|field| *field == "inet") else {
            continue;
        };
        let Some(address) = fields
            .get(inet + 1)
            .and_then(|value| Ipv4Addr::from_str(value).ok())
        else {
            continue;
        };
        let Some(netmask) = fields
            .iter()
            .position(|field| *field == "netmask")
            .and_then(|index| fields.get(index + 1))
        else {
            continue;
        };
        let Some(prefix) = parse_netmask(netmask) else {
            continue;
        };
        return Ipv4Cidr::new(address, prefix);
    }
    None
}

/// macOS `ifconfig` prints the netmask as `0xffffff00`; accept dotted decimals
/// and a bare prefix too, so the parser is testable on other text.
fn parse_netmask(value: &str) -> Option<u8> {
    if let Some(hex) = value.strip_prefix("0x") {
        let raw = u32::from_str_radix(hex, 16).ok()?;
        return Some(raw.count_ones() as u8);
    }
    if let Ok(prefix) = value.parse::<u8>() {
        return (prefix <= 32).then_some(prefix);
    }
    let address = Ipv4Addr::from_str(value).ok()?;
    Some(u32::from(address).count_ones() as u8)
}

/// Detect the VZ NAT subnet from the host bridge, if possible. There is none
/// on Linux.
pub fn detect_guest_network() -> Option<Ipv4Cidr> {
    if cfg!(target_os = "linux") {
        return None;
    }
    let output = std::process::Command::new(IFCONFIG).output().ok()?;
    if !output.status.success() {
        return None;
    }
    guest_network_from_ifconfig(&String::from_utf8_lossy(&output.stdout))
}

/// Validate an address reported by the guest (M0-L11).
///
/// * the text must be exactly one IPv4 literal (no mask, port, or hostname);
/// * it must fall inside the host's virtual network subnet.
pub fn validate_guest_ip(value: &str, network: Ipv4Cidr) -> Result<Ipv4Addr, String> {
    if value.is_empty() {
        return Err("the guest reported an empty address".to_string());
    }
    if value.contains('/') {
        return Err(format!(
            "guest reported `{value}`; an address with a prefix length is not accepted, \
             expected a plain IPv4 address"
        ));
    }
    let address = Ipv4Addr::from_str(value)
        .map_err(|_| format!("guest reported `{value}`, which is not an IPv4 address"))?;
    if !network.contains(address) {
        return Err(format!(
            "guest reported `{value}`, which is outside the host's virtual network {}/{}",
            network.network(),
            network.prefix()
        ));
    }
    Ok(address)
}

/// The effective network: detected from `ifconfig` when possible, else the
/// documented default.
pub fn guest_network() -> Ipv4Cidr {
    detect_guest_network().unwrap_or_else(|| {
        Ipv4Cidr::from_str(DEFAULT_GUEST_NETWORK).expect("the default subnet is valid")
    })
}

/// Convenience wrapper used by the manager.
pub fn default_guest_network() -> Ipv4Cidr {
    Ipv4Cidr::from_str(DEFAULT_GUEST_NETWORK).expect("the default subnet is valid")
}

/// The ifconfig path is platform-specific; keeping the constant here makes it
/// obvious that detection is best-effort.
pub const IFCONFIG: &str = "/sbin/ifconfig";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_documented_default() {
        let network: Ipv4Cidr = DEFAULT_GUEST_NETWORK.parse().unwrap();
        assert_eq!(network.network(), Ipv4Addr::new(192, 168, 64, 0));
        assert_eq!(network.prefix(), 24);
        assert!(network.contains(Ipv4Addr::new(192, 168, 64, 5)));
        assert!(!network.contains(Ipv4Addr::new(192, 168, 65, 5)));
        assert!(!network.contains(Ipv4Addr::new(10, 0, 0, 1)));
    }

    #[test]
    fn rejects_malformed_subnets() {
        for value in [
            "192.168.64.0",
            "192.168.64.0/33",
            "192.168.64.0/x",
            "nope/24",
            "1.2.3.4/24",
        ] {
            assert!(value.parse::<Ipv4Cidr>().is_err(), "`{value}` should fail");
        }
    }

    #[test]
    fn reads_a_bridge_from_ifconfig() {
        let text = "\
lo0: flags=8049<UP,LOOPBACK,RUNNING,MULTICAST> mtu 16384
\tinet 127.0.0.1 netmask 0xff000000
en0: flags=8863<UP,BROADCAST,SMART,RUNNING,SIMPLEX,MULTICAST> mtu 1500
\tinet 192.168.1.20 netmask 0xffffff00 broadcast 192.168.1.255
bridge100: flags=8863<UP,BROADCAST,SMART,RUNNING,SIMPLEX,MULTICAST> mtu 1500
\tinet 192.168.64.1 netmask 0xffffff00 broadcast 192.168.64.255
";
        let network = guest_network_from_ifconfig(text).expect("bridge100 must be detected");
        assert_eq!(network.network(), Ipv4Addr::new(192, 168, 64, 0));
        assert_eq!(network.prefix(), 24);
        assert_eq!(guest_network_from_ifconfig(""), None);
        assert_eq!(
            guest_network_from_ifconfig("en0: flags\n\tinet 10.0.0.1 netmask 0xffffff00\n"),
            None
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn on_linux_the_guest_network_is_the_default_whatever_bridges_the_host_has() {
        assert_eq!(detect_guest_network(), None);
        assert_eq!(guest_network(), default_guest_network());
    }

    #[test]
    fn l11_accepts_an_address_inside_the_guest_network() {
        let network = default_guest_network();
        assert_eq!(
            validate_guest_ip("192.168.64.5", network),
            Ok(Ipv4Addr::new(192, 168, 64, 5))
        );
        assert!(validate_guest_ip("192.168.64.255", network).is_ok());
    }

    #[test]
    fn l11_rejects_non_ipv4_out_of_subnet_and_masked_addresses() {
        let network = default_guest_network();
        for value in ["", "hello", "192.168.64", "192.168.64.5.6", "::1"] {
            let error = validate_guest_ip(value, network).unwrap_err();
            assert!(error.contains(value) || value.is_empty(), "{error}");
        }
        let error = validate_guest_ip("10.0.0.1", network).unwrap_err();
        assert!(error.contains("outside"), "{error}");
        let error = validate_guest_ip("192.168.64.5/24", network).unwrap_err();
        assert!(error.contains("prefix"), "{error}");
    }
}
