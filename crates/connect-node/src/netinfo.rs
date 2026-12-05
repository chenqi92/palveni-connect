//! Which addresses count as this machine, and which as the home network.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, UdpSocket};

/// The addresses this machine reaches other networks from, one per IP
/// family: a UDP socket "connected" to a documentation address learns its
/// source address without sending anything.
pub fn primary_ips() -> Vec<IpAddr> {
    let probes: [(SocketAddr, SocketAddr); 2] = [
        (
            SocketAddr::from((Ipv4Addr::UNSPECIFIED, 0)),
            SocketAddr::from(([192, 0, 2, 1], 9)),
        ),
        (
            SocketAddr::from((Ipv6Addr::UNSPECIFIED, 0)),
            SocketAddr::from(([0x2001, 0xdb8, 0, 0, 0, 0, 0, 1], 9)),
        ),
    ];
    probes
        .into_iter()
        .filter_map(|(bind, remote)| {
            let socket = UdpSocket::bind(bind).ok()?;
            socket.connect(remote).ok()?;
            let ip = socket.local_addr().ok()?.ip();
            (!ip.is_unspecified()).then_some(ip)
        })
        .collect()
}

fn canonical(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(IpAddr::V6(v6), IpAddr::V4),
        v4 => v4,
    }
}

/// Loopback, private (RFC 1918), link-local, or IPv6 unique local
/// (fc00::/7); the shared address space 100.64.0.0/10 only when allowed.
pub fn is_local_network(ip: IpAddr, allow_cgnat: bool) -> bool {
    match canonical(ip) {
        IpAddr::V4(v4) => {
            let [a, b, ..] = v4.octets();
            v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || (allow_cgnat && a == 100 && (64..128).contains(&b))
        }
        IpAddr::V6(v6) => {
            let first = v6.segments()[0];
            v6.is_loopback() || (first & 0xfe00) == 0xfc00 || (first & 0xffc0) == 0xfe80
        }
    }
}

/// Whether `ip` is this machine: loopback, the unspecified address (which
/// connects to this machine), or one of `own`.
pub fn is_this_machine(ip: IpAddr, own: &[IpAddr]) -> bool {
    let ip = canonical(ip);
    ip.is_loopback() || ip.is_unspecified() || own.iter().any(|own| canonical(*own) == ip)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(text: &str) -> IpAddr {
        text.parse().unwrap()
    }

    #[test]
    fn home_network_addresses() {
        for local in [
            "127.0.0.1",
            "10.1.2.3",
            "172.16.0.1",
            "172.31.255.255",
            "192.168.1.10",
            "169.254.1.1",
            "::1",
            "fd12:3456::1",
            "fe80::1",
            "::ffff:192.168.1.10",
        ] {
            assert!(is_local_network(ip(local), false), "{local}");
        }
        for public in [
            "8.8.8.8",
            "172.32.0.1",
            "100.64.0.1",
            "2408:8000::1",
            "2001:db8::1",
            "::ffff:8.8.8.8",
            "0.0.0.0",
        ] {
            assert!(!is_local_network(ip(public), false), "{public}");
        }
        assert!(is_local_network(ip("100.100.1.1"), true));
        assert!(!is_local_network(ip("100.128.0.1"), true));
    }

    #[test]
    fn this_machine() {
        let own = [ip("192.168.1.10")];
        assert!(is_this_machine(ip("127.0.0.1"), &own));
        assert!(is_this_machine(ip("0.0.0.0"), &own));
        assert!(is_this_machine(ip("::ffff:192.168.1.10"), &own));
        assert!(!is_this_machine(ip("192.168.1.11"), &own));
    }
}
