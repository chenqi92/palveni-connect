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

/// Maximum local interface addresses bound/advertised on a node so STUN
/// reflexive and port-mapped external addresses always fit inside iroh's
/// 32-slot QNT candidate set (`MAX_QNT_ADDRESSES = 32`).
pub const MAX_ADVERTISED_LOCAL_ADDRS: usize = 24;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InterfaceAddr {
    pub ifname: Option<String>,
    pub ip: IpAddr,
    pub prefix_len: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BindTarget {
    pub ip: IpAddr,
    pub prefix_len: u8,
    pub is_default_route: bool,
    pub is_required: bool,
}

/// Container and hypervisor internal bridge / veth interfaces whose subnet
/// addresses are unreachable from client devices and otherwise flood iroh's
/// 32-address QNT table on Docker-heavy NAS hosts.
///
/// Real host LAN bridges such as `br0` (Unraid / KVM), `br-lan` (OpenWrt)
/// and `ovs_eth0` (Synology VMM) are intentionally kept.
pub fn is_virtual_container_if(name: &str) -> bool {
    let name = name.trim();
    if name.starts_with("docker")
        || name.starts_with("veth")
        || name.starts_with("cni")
        || name.starts_with("flannel")
        || name.starts_with("cali")
        || name.starts_with("cilium")
        || name.starts_with("kube-ipvs")
        || name.starts_with("podman")
        || name.starts_with("nerdctl")
        || name.starts_with("virbr")
        || name.starts_with("lxcbr")
        || name.starts_with("lxdbr")
    {
        return true;
    }
    // Docker user-defined bridge networks are named `br-<12 hex digits>`.
    if let Some(rest) = name.strip_prefix("br-") {
        return (8..=16).contains(&rest.len()) && rest.bytes().all(|b| b.is_ascii_hexdigit());
    }
    false
}

/// Parses Linux `/proc/net/fib_trie`, `/proc/net/route`, and
/// `/proc/net/if_inet6` without external commands (`iproute2` is absent in
/// slim containers) or `unsafe` `getifaddrs`.
pub fn parse_linux_interfaces(
    fib_trie: &str,
    proc_route: &str,
    if_inet6: &str,
) -> Vec<InterfaceAddr> {
    struct DirectRoute {
        ifname: String,
        dest: u32,
        mask: u32,
        prefix_len: u8,
    }

    let mut routes: Vec<DirectRoute> = proc_route
        .lines()
        .skip(1)
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            let ifname = fields.next()?;
            let dest_hex = fields.next()?;
            let gw_hex = fields.next()?;
            let flags_hex = fields.next()?;
            let _refcnt = fields.next()?;
            let _use = fields.next()?;
            let _metric = fields.next()?;
            let mask_hex = fields.next()?;
            let flags = u32::from_str_radix(flags_hex, 16).ok()?;
            let gw = u32::from_str_radix(gw_hex, 16).ok()?;
            let raw_mask = u32::from_str_radix(mask_hex, 16).ok()?;
            // RTF_UP (0x1), direct subnet (gateway == 0, non-zero netmask).
            if (flags & 0x1) == 0 || gw != 0 || raw_mask == 0 {
                return None;
            }
            let raw_dest = u32::from_str_radix(dest_hex, 16).ok()?;
            let dest = u32::from(Ipv4Addr::from(raw_dest.to_ne_bytes()));
            let mask = u32::from(Ipv4Addr::from(raw_mask.to_ne_bytes()));
            let prefix_len = u8::try_from(mask.leading_ones()).ok()?;
            Some(DirectRoute {
                ifname: ifname.to_owned(),
                dest,
                mask,
                prefix_len,
            })
        })
        .collect();
    routes.sort_by_key(|a| std::cmp::Reverse(a.prefix_len));

    let mut out = Vec::new();
    let mut seen = Vec::new();
    let mut push_unique = |entry: InterfaceAddr| {
        if !seen.contains(&entry.ip) {
            seen.push(entry.ip);
            out.push(entry);
        }
    };

    let mut in_local = false;
    let mut pending_v4: Option<Ipv4Addr> = None;
    for line in fib_trie.lines() {
        let trimmed = line.trim();
        if trimmed == "Local:" {
            in_local = true;
            pending_v4 = None;
            continue;
        }
        if !in_local {
            continue;
        }
        if trimmed.ends_with(':') && !trimmed.starts_with('|') && !trimmed.starts_with('+') {
            break;
        }
        if let Some(addr_text) = trimmed.strip_prefix("|-- ") {
            pending_v4 = addr_text.trim().parse::<Ipv4Addr>().ok();
            continue;
        }
        if trimmed.starts_with("/32 host LOCAL")
            && let Some(v4) = pending_v4.take()
            && !v4.is_loopback()
            && !v4.is_link_local()
            && !v4.is_unspecified()
            && !v4.is_broadcast()
            && !v4.is_multicast()
        {
            let ip_u32 = u32::from(v4);
            let matched = routes
                .iter()
                .find(|route| (ip_u32 & route.mask) == (route.dest & route.mask));
            push_unique(InterfaceAddr {
                ifname: matched.map(|route| route.ifname.clone()),
                ip: IpAddr::V4(v4),
                prefix_len: matched.map_or(32, |route| route.prefix_len),
            });
        }
    }

    for line in if_inet6.lines() {
        let mut fields = line.split_whitespace();
        let (
            Some(hex_ip),
            Some(_idx),
            Some(prefix_hex),
            Some(_scope),
            Some(flags_hex),
            Some(ifname),
        ) = (
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
        )
        else {
            continue;
        };
        if hex_ip.len() != 32 {
            continue;
        }
        let Ok(flags) = u8::from_str_radix(flags_hex, 16) else {
            continue;
        };
        // Skip IFA_F_TENTATIVE (0x40) addresses that cannot bind yet.
        if (flags & 0x40) != 0 {
            continue;
        }
        let Ok(prefix_len) = u8::from_str_radix(prefix_hex, 16) else {
            continue;
        };
        let mut octets = [0u8; 16];
        let mut valid_hex = true;
        for (i, slot) in octets.iter_mut().enumerate() {
            if let Ok(byte) = u8::from_str_radix(&hex_ip[i * 2..i * 2 + 2], 16) {
                *slot = byte;
            } else {
                valid_hex = false;
                break;
            }
        }
        if !valid_hex {
            continue;
        }
        let v6 = Ipv6Addr::from(octets);
        if v6.is_loopback()
            || v6.is_unspecified()
            || v6.is_multicast()
            || (v6.segments()[0] & 0xffc0) == 0xfe80
        {
            continue;
        }
        push_unique(InterfaceAddr {
            ifname: Some(ifname.to_owned()),
            ip: IpAddr::V6(v6),
            prefix_len: prefix_len.min(128),
        });
    }

    out
}

fn address_priority(ip: IpAddr, primary: &[IpAddr]) -> u8 {
    if primary.iter().any(|own| canonical(*own) == canonical(ip)) {
        return 0;
    }
    if !is_local_network(ip, true) {
        return 1;
    }
    match ip {
        // Common home LAN subnets ahead of 10.0.0.0/8 and 172.16.0.0/12.
        IpAddr::V4(v4) if v4.octets()[0] == 192 && v4.octets()[1] == 168 => 2,
        _ => 3,
    }
}

/// Orders `BindTarget`s so non-default routes come BEFORE the single default
/// route of each IP family (`iroh 1.6.0` rejects any user-defined bind added
/// after a default-route bind of the same family).
pub fn build_bind_targets(
    entries: &[(IpAddr, u8)],
    primary: &[IpAddr],
    require_first: bool,
) -> Vec<BindTarget> {
    let mut unique: Vec<(IpAddr, u8)> = Vec::new();
    for &(ip, prefix_len) in entries {
        let ip = canonical(ip);
        if ip.is_unspecified() || ip.is_multicast() {
            continue;
        }
        let max_prefix = if ip.is_ipv4() { 32 } else { 128 };
        let prefix = prefix_len.min(max_prefix);
        if !unique.iter().any(|(seen, _)| *seen == ip) {
            unique.push((ip, prefix));
        }
    }
    if unique.is_empty() {
        return Vec::new();
    }

    let default_v4 = unique
        .iter()
        .position(|(ip, _)| ip.is_ipv4() && primary.contains(ip))
        .or_else(|| unique.iter().position(|(ip, _)| ip.is_ipv4()));
    let default_v6 = unique
        .iter()
        .position(|(ip, _)| ip.is_ipv6() && primary.contains(ip))
        .or_else(|| unique.iter().position(|(ip, _)| ip.is_ipv6()));

    let mut non_defaults = Vec::new();
    let mut defaults = Vec::new();
    for (idx, &(ip, prefix_len)) in unique.iter().enumerate() {
        let is_default = Some(idx) == default_v4 || Some(idx) == default_v6;
        // A non-default socket in iroh must have a non-zero prefix so its
        // subnet does not swallow all destinations.
        let effective_prefix = if !is_default && prefix_len == 0 {
            if ip.is_ipv4() { 32 } else { 128 }
        } else {
            prefix_len
        };
        let target = BindTarget {
            ip,
            prefix_len: effective_prefix,
            is_default_route: is_default,
            is_required: require_first && Some(idx) == default_v4.or(default_v6),
        };
        if is_default {
            defaults.push(target);
        } else {
            non_defaults.push(target);
        }
    }
    non_defaults.extend(defaults);
    non_defaults
}

/// Converts explicit `bind = [...]` IPs from configuration into ordered
/// `BindTarget`s.
pub fn explicit_bind_targets(ips: &[IpAddr], primary: &[IpAddr]) -> Vec<BindTarget> {
    let entries: Vec<(IpAddr, u8)> = ips
        .iter()
        .map(|&ip| {
            let max_prefix = if canonical(ip).is_ipv4() { 32 } else { 128 };
            (ip, max_prefix)
        })
        .collect();
    build_bind_targets(&entries, primary, true)
}

/// Chooses non-virtual host addresses to bind when container bridges exist
/// or local addresses would exceed `MAX_ADVERTISED_LOCAL_ADDRS`. Returns
/// `None` on ordinary hosts so wildcard `0.0.0.0` / `[::]` binding stays the
/// default.
pub fn select_auto_bind_targets(
    discovered: &[InterfaceAddr],
    primary: &[IpAddr],
) -> Option<(Vec<BindTarget>, usize)> {
    let is_primary = |ip: IpAddr| primary.iter().any(|own| canonical(*own) == canonical(ip));
    let skipped_virtual = discovered
        .iter()
        .filter(|entry| {
            !is_primary(entry.ip) && entry.ifname.as_deref().is_some_and(is_virtual_container_if)
        })
        .count();

    if skipped_virtual == 0 && discovered.len() <= MAX_ADVERTISED_LOCAL_ADDRS {
        return None;
    }

    let mut kept: Vec<InterfaceAddr> = discovered
        .iter()
        .filter(|entry| {
            is_primary(entry.ip) || !entry.ifname.as_deref().is_some_and(is_virtual_container_if)
        })
        .cloned()
        .collect();

    for &ip in primary {
        let ip = canonical(ip);
        if !ip.is_loopback()
            && !ip.is_unspecified()
            && !kept.iter().any(|entry| canonical(entry.ip) == ip)
        {
            kept.push(InterfaceAddr {
                ifname: None,
                ip,
                prefix_len: if ip.is_ipv4() { 24 } else { 64 },
            });
        }
    }

    kept.sort_by_key(|entry| address_priority(entry.ip, primary));
    kept.truncate(MAX_ADVERTISED_LOCAL_ADDRS);

    let pairs: Vec<(IpAddr, u8)> = kept
        .iter()
        .map(|entry| (entry.ip, entry.prefix_len))
        .collect();
    let targets = build_bind_targets(&pairs, primary, false);
    (!targets.is_empty()).then_some((targets, skipped_virtual))
}

/// Inspects the running host and returns explicit bind targets only when
/// virtual container bridges or excessive local addresses are present.
pub fn auto_bind_targets() -> Option<(Vec<BindTarget>, usize)> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    let fib_trie = std::fs::read_to_string("/proc/net/fib_trie").ok()?;
    let proc_route = std::fs::read_to_string("/proc/net/route").unwrap_or_default();
    let if_inet6 = std::fs::read_to_string("/proc/net/if_inet6").unwrap_or_default();
    let discovered = parse_linux_interfaces(&fib_trie, &proc_route, &if_inet6);
    select_auto_bind_targets(&discovered, &primary_ips())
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

    #[test]
    fn virtual_container_interface_names() {
        for virt in [
            "docker0",
            "docker_gwbridge",
            "br-0123456789ab",
            "veth99aabb",
            "cni0",
            "flannel.1",
            "cali88ff11",
            "podman0",
            "virbr0",
            "lxdbr0",
        ] {
            assert!(is_virtual_container_if(virt), "{virt} should be filtered");
        }
        for real in [
            "eth0",
            "enp3s0",
            "wlan0",
            "ovs_eth0",
            "br0",
            "br-lan",
            "bond0",
            "tailscale0",
            "wg0",
        ] {
            assert!(!is_virtual_container_if(real), "{real} must be kept");
        }
    }

    fn route_hex(addr: Ipv4Addr) -> String {
        format!("{:08X}", u32::from_ne_bytes(addr.octets()))
    }

    #[test]
    fn filters_docker_bridges_and_caps_qnt_candidates_on_multi_nic_nas() {
        let mut fib = String::from("Main:\nLocal:\n  |-- 127.0.0.1\n     /32 host LOCAL\n");
        let mut route = String::from(
            "Iface\tDestination\tGateway\tFlags\tRefCnt\tUse\tMetric\tMask\tMTU\tWindow\tIRTT\n",
        );
        let mask24 = route_hex(Ipv4Addr::new(255, 255, 255, 0));
        let mask16 = route_hex(Ipv4Addr::new(255, 255, 0, 0));

        // Real NAS interfaces: eth0 (192.168.1.10/24) and Synology ovs_eth0 (192.168.2.10/24).
        fib.push_str("  |-- 192.168.1.10\n     /32 host LOCAL\n");
        route.push_str(&format!(
            "eth0\t{}\t00000000\t0001\t0\t0\t100\t{mask24}\t0\t0\t0\n",
            route_hex(Ipv4Addr::new(192, 168, 1, 0))
        ));
        fib.push_str("  |-- 192.168.2.10\n     /32 host LOCAL\n");
        route.push_str(&format!(
            "ovs_eth0\t{}\t00000000\t0001\t0\t0\t100\t{mask24}\t0\t0\t0\n",
            route_hex(Ipv4Addr::new(192, 168, 2, 0))
        ));

        // 42 Docker bridge networks in 10.200.x.0/24 and 172.17-31.0.0/16.
        fib.push_str("  |-- 172.17.0.1\n     /32 host LOCAL\n");
        route.push_str(&format!(
            "docker0\t{}\t00000000\t0001\t0\t0\t0\t{mask16}\t0\t0\t0\n",
            route_hex(Ipv4Addr::new(172, 17, 0, 0))
        ));
        for idx in 0..41u8 {
            let ip_v4 = Ipv4Addr::new(10, 200, idx, 1);
            let net_v4 = Ipv4Addr::new(10, 200, idx, 0);
            let br_name = format!("br-{idx:012x}");
            fib.push_str(&format!("  |-- {ip_v4}\n     /32 host LOCAL\n"));
            route.push_str(&format!(
                "{br_name}\t{}\t00000000\t0001\t0\t0\t0\t{mask24}\t0\t0\t0\n",
                route_hex(net_v4)
            ));
        }

        let if_inet6 = "\
00000000000000000000000000000001 01 80 10 80       lo\n\
fe80000000000000021132fffe123456 02 40 20 80     eth0\n\
24088000000000000000000000000010 02 40 00 00     eth0\n\
fd00deadbeef00000000000000000001 09 40 00 00  docker0\n";

        let discovered = parse_linux_interfaces(&fib, &route, if_inet6);
        assert_eq!(discovered.len(), 46);

        let primary = [ip("192.168.1.10"), ip("2408:8000::10")];
        let (targets, skipped_virtual) =
            select_auto_bind_targets(&discovered, &primary).expect("should filter virtual NICs");
        assert_eq!(skipped_virtual, 43);
        assert_eq!(targets.len(), 3);
        assert!(targets.len() <= MAX_ADVERTISED_LOCAL_ADDRS);

        // Non-default 192.168.2.10 comes BEFORE default-route 192.168.1.10 and 2408:8000::10.
        assert_eq!(targets[0].ip, ip("192.168.2.10"));
        assert!(!targets[0].is_default_route);
        assert!(
            targets
                .iter()
                .any(|t| t.ip == ip("192.168.1.10") && t.is_default_route)
        );
        assert!(
            targets
                .iter()
                .any(|t| t.ip == ip("2408:8000::10") && t.is_default_route)
        );
    }

    #[test]
    fn ordinary_host_without_virtual_bridges_keeps_wildcard_bind() {
        let mask24 = route_hex(Ipv4Addr::new(255, 255, 255, 0));
        let fib = "Local:\n  |-- 192.168.1.10\n     /32 host LOCAL\n";
        let route = format!(
            "Iface\tDestination\tGateway\tFlags\tRefCnt\tUse\tMetric\tMask\tMTU\tWindow\tIRTT\n\
             eth0\t{}\t00000000\t0001\t0\t0\t100\t{mask24}\t0\t0\t0\n",
            route_hex(Ipv4Addr::new(192, 168, 1, 0))
        );
        let if_inet6 = "24088000000000000000000000000010 02 40 00 00 eth0\n";
        let discovered = parse_linux_interfaces(fib, &route, if_inet6);
        assert_eq!(discovered.len(), 2);
        assert!(select_auto_bind_targets(&discovered, &[ip("192.168.1.10")]).is_none());
    }
}
