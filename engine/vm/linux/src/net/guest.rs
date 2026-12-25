//! The guest's side of the network: the control directory's `net` file.

use std::net::Ipv4Addr;
use std::path::Path;

use crate::error::HelperError;
use crate::options::ServeOptions;

/// The guest's side of the network, from the control directory's `net` file
/// (`address=<ipv4>/<prefix>`, `gateway=`, `dns=`), which the runtime writes
/// before the start. Without the file: the default subnet and an address in it,
/// which the guest then gets by DHCP.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuestNet {
    pub address: Ipv4Addr,
    pub prefix: u8,
    pub gateway: Ipv4Addr,
    pub dns: Ipv4Addr,
}

impl Default for GuestNet {
    fn default() -> Self {
        Self {
            address: Ipv4Addr::new(192, 168, 64, 200),
            prefix: 24,
            gateway: Ipv4Addr::new(192, 168, 64, 1),
            dns: Ipv4Addr::new(192, 168, 64, 1),
        }
    }
}

impl GuestNet {
    /// A file that the guest refuses is not an error here: the machine starts
    /// on the default network, and the guest's bootstrap reports what is wrong
    /// through `failed`, the way it does on macOS. The second value then says
    /// so for the log. A file that the guest accepts and that neither network
    /// can carry is refused.
    pub fn of(options: &ServeOptions) -> Result<(Self, Option<String>), HelperError> {
        let path = options.control_dir().join("net");
        let (net, complaint) = match Self::read(&path) {
            Ok(net) => (net, None),
            Err(reason) => (
                Self::default(),
                Some(format!(
                    "{}: {reason}; the guest will refuse it",
                    path.display()
                )),
            ),
        };
        net.usable()
            .map_err(|reason| HelperError::paths(format!("{}: {reason}", path.display())))?;
        Ok((net, complaint))
    }

    /// QEMU's isolated network gives the guest an address by DHCP, but names no
    /// gateway, and without one the guest's firewall fails the start. So a
    /// machine that was started by hand, without a `net` file, gets one.
    pub fn write_if_missing(&self, options: &ServeOptions) -> Result<(), HelperError> {
        let path = options.control_dir().join("net");
        if path.symlink_metadata().is_ok() {
            return Ok(());
        }
        let text = format!(
            "address={}/{}\ngateway={}\ndns={}\n",
            self.address, self.prefix, self.gateway, self.dns
        );
        std::fs::write(&path, text)
            .map_err(|error| HelperError::paths(format!("{}: {error}", path.display())))
    }

    fn read(path: &Path) -> Result<Self, String> {
        // The guest asks for DHCP when `net` is not a regular file.
        if !path.is_file() {
            return Ok(Self::default());
        }
        let bytes = std::fs::read(path).map_err(|error| error.to_string())?;
        Self::parse(&String::from_utf8_lossy(&bytes))
    }

    /// The rules of `read_net_config` in the guest's bootstrap: each key once,
    /// no other line, not even an empty one.
    fn parse(text: &str) -> Result<Self, String> {
        let (mut address, mut gateway, mut dns) = (None, None, None);
        for line in text.strip_suffix('\n').unwrap_or(text).split('\n') {
            let (slot, value) = match line.split_once('=') {
                Some(("address", value)) => (&mut address, value),
                Some(("gateway", value)) => (&mut gateway, value),
                Some(("dns", value)) => (&mut dns, value),
                _ => return Err(format!("unexpected line {line:?}")),
            };
            if slot.replace(value).is_some() {
                return Err(format!("a second line {line:?}"));
            }
        }
        let address = address.ok_or("address= is missing")?;
        let (ip, prefix) = address
            .split_once('/')
            .ok_or("the address has no prefix length")?;
        let net = Self {
            address: ipv4(ip)?,
            prefix: prefix
                .parse()
                .ok()
                .filter(|length| *length <= 32 && !prefix.starts_with('+'))
                .ok_or_else(|| format!("{prefix:?} is not a prefix length"))?,
            gateway: ipv4(gateway.ok_or("gateway= is missing")?)?,
            dns: ipv4(dns.ok_or("dns= is missing")?)?,
        };
        if net.contains(net.gateway) {
            Ok(net)
        } else {
            Err(format!("the gateway {} is in another subnet", net.gateway))
        }
    }

    /// Both networks play the gateway and give the guest its one address, and
    /// QEMU's needs a third one for a name server.
    fn usable(&self) -> Result<(), String> {
        if !(4..=29).contains(&self.prefix) {
            Err(format!(
                "a subnet /{} is not possible here (/4 to /29)",
                self.prefix
            ))
        } else if self.address == self.gateway {
            Err(format!(
                "{} is the address of both the guest and its gateway",
                self.address
            ))
        } else {
            Ok(())
        }
    }

    fn mask(&self) -> u32 {
        u32::MAX
            .checked_shl(32 - u32::from(self.prefix))
            .unwrap_or(0)
    }

    pub fn network(&self) -> Ipv4Addr {
        Ipv4Addr::from(u32::from(self.address) & self.mask())
    }

    fn contains(&self, address: Ipv4Addr) -> bool {
        u32::from(address) & self.mask() == u32::from(self.network())
    }

    /// Where the network must answer DNS queries: the gateway, unless the file
    /// names another address inside the subnet.
    pub fn resolver(&self) -> Ipv4Addr {
        if self.contains(self.dns) && self.dns != self.address {
            self.dns
        } else {
            self.gateway
        }
    }

    /// The first host address of the subnet that is nobody's.
    pub fn spare(&self) -> Ipv4Addr {
        (1..=3)
            .map(|offset| Ipv4Addr::from(u32::from(self.network()) + offset))
            .find(|address| ![self.address, self.gateway].contains(address))
            .unwrap_or(self.gateway)
    }
}

fn ipv4(text: &str) -> Result<Ipv4Addr, String> {
    text.parse()
        .map_err(|_| format!("{text:?} is not an IPv4 address"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::options::tests::sample;
    use crate::sys::tests::TempDir;

    const GOOD: &str = "address=192.168.64.207/24\ngateway=192.168.64.1\ndns=192.168.64.1\n";

    fn options(directory: &TempDir, net: Option<&str>) -> ServeOptions {
        let mut options = sample();
        options.state_dir = directory.0.clone();
        std::fs::create_dir(options.control_dir()).expect("a control directory");
        if let Some(text) = net {
            std::fs::write(options.control_dir().join("net"), text).expect("a net file");
        }
        options
    }

    #[test]
    fn the_file_the_runtime_writes_is_read() {
        let net = GuestNet::parse(GOOD).expect("a net file");
        assert_eq!(net.address, Ipv4Addr::new(192, 168, 64, 207));
        assert_eq!(net.prefix, 24);
        assert_eq!(net.network(), Ipv4Addr::new(192, 168, 64, 0));
        assert_eq!(net.gateway, Ipv4Addr::new(192, 168, 64, 1));
        assert_eq!(net.resolver(), net.gateway);
        assert_eq!(net.spare(), Ipv4Addr::new(192, 168, 64, 2));
        assert_eq!(net.usable(), Ok(()));
    }

    #[test]
    fn the_order_of_the_keys_and_the_last_line_end_do_not_matter() {
        let text = "dns=192.168.64.1\naddress=192.168.64.207/24\ngateway=192.168.64.1";
        assert_eq!(GuestNet::parse(text), GuestNet::parse(GOOD));
    }

    #[test]
    fn what_the_guest_refuses_is_refused() {
        for text in [
            "",
            "\n",
            "address=192.168.64.2/24\n",
            "address=192.168.64.2/24\ngateway=192.168.64.1\n",
            "address=192.168.64.2\ngateway=192.168.64.1\ndns=192.168.64.1\n",
            "address=192.168.64.2/24/1\ngateway=192.168.64.1\ndns=192.168.64.1\n",
            "address=192.168.64.2/33\ngateway=192.168.64.1\ndns=192.168.64.1\n",
            "address=192.168.64.2/+24\ngateway=192.168.64.1\ndns=192.168.64.1\n",
            "address=192.168.64.2/\ngateway=192.168.64.1\ndns=192.168.64.1\n",
            "address=192.168.064.2/24\ngateway=192.168.64.1\ndns=192.168.64.1\n",
            "address=192.168.64.256/24\ngateway=192.168.64.1\ndns=192.168.64.1\n",
            "address=fe80::1/24\ngateway=192.168.64.1\ndns=192.168.64.1\n",
            "address=192.168.64.2/24\ngateway=192.168.65.1\ndns=192.168.64.1\n",
            "address=192.168.64.2/24\r\ngateway=192.168.64.1\r\ndns=192.168.64.1\r\n",
            &format!("{GOOD}\n"),
            &format!("{GOOD}mtu=1500\n"),
            &format!("{GOOD}dns=192.168.64.1\n"),
        ] {
            assert!(GuestNet::parse(text).is_err(), "{text:?}");
        }
    }

    #[test]
    fn without_a_file_the_guest_gets_the_default_address() {
        let directory = TempDir::new("net-none");
        assert_eq!(
            GuestNet::of(&options(&directory, None)),
            Ok((GuestNet::default(), None))
        );
        assert_eq!(GuestNet::default().usable(), Ok(()));
    }

    #[test]
    fn a_file_is_written_only_where_there_is_none() {
        let directory = TempDir::new("net-write");
        let options = options(&directory, None);
        let net = GuestNet::default();
        net.write_if_missing(&options).expect("a new file");
        let path = options.control_dir().join("net");
        assert_eq!(GuestNet::read(&path), Ok(net.clone()));
        std::fs::write(&path, GOOD).expect("the runtime's file");
        net.write_if_missing(&options).expect("nothing to do");
        assert_eq!(std::fs::read_to_string(&path).expect("the file"), GOOD);
    }

    #[test]
    fn a_file_the_guest_will_refuse_does_not_stop_the_start() {
        let directory = TempDir::new("net-bad");
        let options = options(&directory, Some("\u{0}nonsense"));
        let (net, complaint) = GuestNet::of(&options).expect("a network all the same");
        assert_eq!(net, GuestNet::default());
        assert!(complaint.expect("a line for the log").contains("nonsense"));
    }

    #[test]
    fn a_network_nobody_can_offer_is_an_error() {
        let directory = TempDir::new("net-odd");
        let mut options = options(&directory, None);
        for text in [
            "address=10.0.0.1/24\ngateway=10.0.0.1\ndns=10.0.0.1\n",
            "address=10.0.0.1/31\ngateway=10.0.0.0\ndns=10.0.0.0\n",
            "address=10.0.0.1/0\ngateway=1.1.1.1\ndns=1.1.1.1\n",
        ] {
            std::fs::create_dir_all(options.control_dir()).expect("a control directory");
            std::fs::write(options.control_dir().join("net"), text).expect("a net file");
            let error = GuestNet::of(&options).expect_err(text);
            assert_eq!(error.code, 3);
            assert!(error.message.contains("control/net"), "{error}");
        }
        options.state_dir.push("elsewhere");
        assert!(GuestNet::of(&options).is_ok());
    }

    #[test]
    fn names_are_resolved_where_the_guest_asks() {
        let mut net = GuestNet {
            dns: Ipv4Addr::new(192, 168, 64, 3),
            ..GuestNet::default()
        };
        assert_eq!(net.resolver(), net.dns);
        // Outside the subnet the guest reaches it like any other address.
        net.dns = Ipv4Addr::new(9, 9, 9, 9);
        assert_eq!(net.resolver(), net.gateway);
    }

    #[test]
    fn the_spare_address_is_neither_the_guests_nor_the_gateways() {
        let mut net = GuestNet {
            address: Ipv4Addr::new(192, 168, 64, 2),
            ..GuestNet::default()
        };
        assert_eq!(net.spare(), Ipv4Addr::new(192, 168, 64, 3));
        net.gateway = Ipv4Addr::new(192, 168, 64, 3);
        assert_eq!(net.spare(), Ipv4Addr::new(192, 168, 64, 1));
    }
}
