//! Address ranges for allow-lists: `10.0.0.0/24`, `fd00::/8`, or a single
//! address such as `10.0.0.12`.

use std::fmt;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::str::FromStr;

/// One address range. IPv4 addresses written as IPv6 (`::ffff:10.0.0.5`, as
/// a socket bound to `[::]` reports them) count as the IPv4 address.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(try_from = "String")]
pub struct Cidr {
    network: IpAddr,
    prefix: u8,
}

/// Ranges that never route over the public internet: private, shared
/// (carrier-grade NAT, also used by private overlays), loopback and
/// link-local, for IPv4 and IPv6.
const PRIVATE: [(IpAddr, u8); 9] = [
    (IpAddr::V4(Ipv4Addr::new(10, 0, 0, 0)), 8),
    (IpAddr::V4(Ipv4Addr::new(172, 16, 0, 0)), 12),
    (IpAddr::V4(Ipv4Addr::new(192, 168, 0, 0)), 16),
    (IpAddr::V4(Ipv4Addr::new(100, 64, 0, 0)), 10),
    (IpAddr::V4(Ipv4Addr::new(127, 0, 0, 0)), 8),
    (IpAddr::V4(Ipv4Addr::new(169, 254, 0, 0)), 16),
    (IpAddr::V6(Ipv6Addr::new(0xfc00, 0, 0, 0, 0, 0, 0, 0)), 7),
    (IpAddr::V6(Ipv6Addr::new(0xfe80, 0, 0, 0, 0, 0, 0, 0)), 10),
    (IpAddr::V6(Ipv6Addr::LOCALHOST), 128),
];

fn mask_v4(ip: Ipv4Addr, prefix: u8) -> u32 {
    let bits = u32::from(ip);
    match prefix {
        0 => 0,
        p => bits & (u32::MAX << (32 - u32::from(p.min(32)))),
    }
}

fn mask_v6(ip: Ipv6Addr, prefix: u8) -> u128 {
    let bits = u128::from(ip);
    match prefix {
        0 => 0,
        p => bits & (u128::MAX << (128 - u32::from(p.min(128)))),
    }
}

impl Cidr {
    /// Whether `ip` lies in this range.
    pub fn contains(&self, ip: IpAddr) -> bool {
        match (self.network, ip.to_canonical()) {
            (IpAddr::V4(network), IpAddr::V4(ip)) => mask_v4(ip, self.prefix) == u32::from(network),
            (IpAddr::V6(network), IpAddr::V6(ip)) => {
                mask_v6(ip, self.prefix) == u128::from(network)
            }
            _ => false,
        }
    }

    /// Whether the whole range lies in a private, loopback or link-local range.
    pub fn is_private(&self) -> bool {
        PRIVATE.iter().any(|&(network, prefix)| {
            prefix <= self.prefix && Self { network, prefix }.contains(self.network)
        })
    }
}

/// Whether `ip` is a private, loopback or link-local address.
pub fn is_private_address(ip: IpAddr) -> bool {
    let ip = ip.to_canonical();
    let prefix = if ip.is_ipv4() { 32 } else { 128 };
    Cidr {
        network: ip,
        prefix,
    }
    .is_private()
}

impl FromStr for Cidr {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let text = text.trim();
        let invalid = || format!("`{text}` is not an address range such as 10.0.0.0/24");
        let (address, prefix) = match text.split_once('/') {
            Some((address, prefix)) => (address, Some(prefix)),
            None => (text, None),
        };
        let address: IpAddr = address.parse().map_err(|_| invalid())?;
        let address = address.to_canonical();
        let max = if address.is_ipv4() { 32 } else { 128 };
        let prefix = match prefix {
            Some(prefix) => prefix
                .parse::<u8>()
                .ok()
                .filter(|prefix| *prefix <= max)
                .ok_or_else(invalid)?,
            None => max,
        };
        // Host bits are dropped: `10.0.0.57/24` means `10.0.0.0/24`.
        let network = match address {
            IpAddr::V4(ip) => IpAddr::V4(Ipv4Addr::from(mask_v4(ip, prefix))),
            IpAddr::V6(ip) => IpAddr::V6(Ipv6Addr::from(mask_v6(ip, prefix))),
        };
        Ok(Self { network, prefix })
    }
}

impl TryFrom<String> for Cidr {
    type Error = String;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        text.parse()
    }
}

impl fmt::Display for Cidr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.network, self.prefix)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cidr(text: &str) -> Cidr {
        text.parse().unwrap()
    }

    fn ip(text: &str) -> IpAddr {
        text.parse().unwrap()
    }

    #[test]
    fn ranges_contain_their_addresses_only() {
        let lan = cidr("10.0.0.0/24");
        assert!(lan.contains(ip("10.0.0.1")));
        assert!(lan.contains(ip("10.0.0.255")));
        assert!(!lan.contains(ip("10.0.1.1")));
        assert!(!lan.contains(ip("192.168.0.1")));
        // A socket bound to [::] sees IPv4 peers as mapped addresses.
        assert!(lan.contains(ip("::ffff:10.0.0.9")));
        assert!(!lan.contains(ip("fd00::1")));
        // Host bits are dropped; a bare address is a range of one.
        assert_eq!(cidr("10.0.0.57/24"), lan);
        assert_eq!(lan.to_string(), "10.0.0.0/24");
        let one = cidr("10.0.0.57");
        assert!(one.contains(ip("10.0.0.57")) && !one.contains(ip("10.0.0.58")));
        let v6 = cidr("fd12:3456::/32");
        assert!(v6.contains(ip("fd12:3456::1")) && !v6.contains(ip("fd12:3457::1")));
        for bad in [
            "",
            "10.0.0.0/33",
            "10.0.0/24",
            "fd00::/129",
            "lan",
            "10.0.0.0/-1",
        ] {
            assert!(bad.parse::<Cidr>().is_err(), "{bad}");
        }
    }

    #[test]
    fn only_private_ranges_count_as_private() {
        for private in [
            "10.0.0.0/24",
            "10.0.0.0/8",
            "172.20.0.0/16",
            "192.168.1.0/24",
            "100.64.0.0/10",
            "127.0.0.1",
            "fd00::/8",
            "fe80::/64",
            "::1",
        ] {
            assert!(cidr(private).is_private(), "{private}");
        }
        for public in [
            "0.0.0.0/0",
            "10.0.0.0/7",
            "172.0.0.0/8",
            "203.0.113.0/24",
            "8.8.8.8",
            "::/0",
            "2001:db8::/32",
        ] {
            assert!(!cidr(public).is_private(), "{public}");
        }
        assert!(is_private_address(ip("10.0.0.57")));
        assert!(is_private_address(ip("::ffff:192.168.1.2")));
        assert!(!is_private_address(ip("203.0.113.9")));
        assert!(!is_private_address(ip("0.0.0.0")));
    }
}
