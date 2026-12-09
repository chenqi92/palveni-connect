//! Bypasses Fake-IP / TUN proxies on client devices so QUIC address discovery
//! (QAD) and direct UDP hole punching use the real physical interface instead
//! of dying inside an IPv4-only packet tunnel (`utun*` / `tun*`).

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, ToSocketAddrs, UdpSocket};
use std::time::Duration;

use iroh::endpoint::{BindOpts, Builder, presets};
use iroh::{Endpoint, RelayMode, RelayUrl};
use tokio::time::timeout;
use tracing::debug;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TunBypassPlan {
    pub physical_v4: Vec<Ipv4Addr>,
    pub fallback_dns: Vec<IpAddr>,
}

/// RFC 2544 benchmark space (`198.18.0.0/15`), universally used by Surge,
/// Clash / Mihomo, Sing-box, Shadowrocket, Loon and OpenWrt Fake-IP TUNs.
pub(crate) fn is_fake_ip_v4(ip: Ipv4Addr) -> bool {
    let [a, b, ..] = ip.octets();
    a == 198 && (b == 18 || b == 19)
}

pub(crate) fn fallback_public_dns() -> Vec<IpAddr> {
    vec![
        IpAddr::from([223, 5, 5, 5]),
        IpAddr::from([119, 29, 29, 29]),
        IpAddr::from([1, 1, 1, 1]),
        IpAddr::from([8, 8, 8, 8]),
    ]
}

/// Source IPv4 selected by the OS default route without sending any packet.
pub(crate) fn primary_outbound_v4() -> Option<Ipv4Addr> {
    let socket = UdpSocket::bind(SocketAddr::from((Ipv4Addr::UNSPECIFIED, 0))).ok()?;
    socket.connect(SocketAddr::from(([192, 0, 2, 1], 9))).ok()?;
    match socket.local_addr().ok()?.ip() {
        IpAddr::V4(v4) if !v4.is_unspecified() => Some(v4),
        _ => None,
    }
}

fn v4_priority(ip: Ipv4Addr) -> u8 {
    let [a, b, ..] = ip.octets();
    if !ip.is_private() && !(a == 100 && (64..128).contains(&b)) {
        return 0; // Public IPv4
    }
    if a == 192 && b == 168 {
        return 1; // Common Wi-Fi / LAN
    }
    if a == 172 && (16..32).contains(&b) {
        return 2;
    }
    if a == 10 {
        return 3;
    }
    4 // CGNAT 100.64.0.0/10
}

/// Picks physical non-virtual IPv4 addresses to bind when a Fake-IP TUN owns
/// the global default route.
pub(crate) fn select_physical_v4_targets(
    candidates: &[IpAddr],
    tun_primary_v4: Option<Ipv4Addr>,
) -> Vec<Ipv4Addr> {
    let mut usable: Vec<Ipv4Addr> = Vec::new();
    for &raw in candidates {
        let v4 = match raw {
            IpAddr::V4(v4) => v4,
            IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
                Some(mapped) => mapped,
                None => continue,
            },
        };
        if v4.is_loopback()
            || v4.is_unspecified()
            || v4.is_link_local()
            || v4.is_multicast()
            || v4.is_broadcast()
            || is_fake_ip_v4(v4)
        {
            continue;
        }
        if !usable.contains(&v4) {
            usable.push(v4);
        }
    }

    // Clash / Sing-box TUNs often assign `172.19.0.1` to the virtual TUN while
    // serving `198.18.0.0/15` Fake-IP DNS. When another routable interface
    // exists, drop the TUN's primary outbound IP so we bind the real NIC.
    if let Some(tun_ip) = tun_primary_v4
        && usable.len() > 1
        && usable.contains(&tun_ip)
    {
        usable.retain(|&ip| ip != tun_ip);
    }

    usable.sort_by_key(|&ip| (v4_priority(ip), ip.octets()));
    usable.truncate(8);
    usable
}

async fn detect_fake_ip_tun(relays: &[RelayUrl]) -> Option<Ipv4Addr> {
    let primary = primary_outbound_v4();
    if primary.is_some_and(is_fake_ip_v4) {
        return primary;
    }
    let host = relays
        .iter()
        .filter_map(|url| url.host_str())
        .find(|host| host.parse::<IpAddr>().is_err())?
        .to_owned();
    let resolved = timeout(
        Duration::from_millis(350),
        tokio::task::spawn_blocking(move || (host.as_str(), 443).to_socket_addrs()),
    )
    .await
    .ok()?
    .ok()?
    .ok()?;
    for addr in resolved {
        if let IpAddr::V4(v4) = addr.ip()
            && is_fake_ip_v4(v4)
        {
            return Some(primary.unwrap_or(Ipv4Addr::new(198, 18, 0, 1)));
        }
    }
    None
}

async fn discover_local_ips() -> Vec<IpAddr> {
    let Ok(probe) = Endpoint::builder(presets::Minimal)
        .relay_mode(RelayMode::Disabled)
        .bind()
        .await
    else {
        return Vec::new();
    };
    let ips: Vec<IpAddr> = probe.addr().ip_addrs().map(SocketAddr::ip).collect();
    probe.close().await;
    ips
}

pub(crate) async fn plan(relays: &[RelayUrl]) -> Option<TunBypassPlan> {
    let tun_v4 = detect_fake_ip_tun(relays).await?;
    let discovered = discover_local_ips().await;
    let physical_v4 = select_physical_v4_targets(&discovered, Some(tun_v4));
    debug!(
        ?tun_v4,
        ?physical_v4,
        "detected Fake-IP TUN; binding physical interfaces for direct UDP traversal"
    );
    Some(TunBypassPlan {
        physical_v4,
        fallback_dns: fallback_public_dns(),
    })
}

/// Applies physical IPv4 + optional wildcard IPv6 binds to an iroh builder.
/// Non-default IPv4 sockets must be registered BEFORE the single default-route
/// IPv4 socket (`iroh` rejects custom binds added after a default route).
pub(crate) fn apply_physical_binds(
    mut builder: Builder,
    physical_v4: &[Ipv4Addr],
) -> Option<Builder> {
    let (&default_v4, extra_v4) = physical_v4.split_first()?;
    builder = builder.clear_ip_transports();
    for &ip in extra_v4 {
        let opts = BindOpts::default()
            .set_prefix_len(32)
            .set_is_default_route(false)
            .set_is_required(false);
        builder = builder
            .bind_addr_with_opts(SocketAddr::from((ip, 0)), opts)
            .ok()?;
    }
    let default_opts = BindOpts::default()
        .set_prefix_len(24)
        .set_is_default_route(true)
        .set_is_required(true);
    builder = builder
        .bind_addr_with_opts(SocketAddr::from((default_v4, 0)), default_opts)
        .ok()?;
    let v6_opts = BindOpts::default()
        .set_is_default_route(true)
        .set_is_required(false);
    builder = builder
        .bind_addr_with_opts(SocketAddr::from((Ipv6Addr::UNSPECIFIED, 0)), v6_opts)
        .ok()?;
    Some(builder)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fake_ip_detection_matches_rfc2544_benchmark_block_only() {
        assert!(is_fake_ip_v4(Ipv4Addr::new(198, 18, 0, 1)));
        assert!(is_fake_ip_v4(Ipv4Addr::new(198, 19, 255, 254)));
        assert!(!is_fake_ip_v4(Ipv4Addr::new(198, 17, 255, 255)));
        assert!(!is_fake_ip_v4(Ipv4Addr::new(198, 20, 0, 1)));
        assert!(!is_fake_ip_v4(Ipv4Addr::new(192, 168, 0, 85)));
    }

    #[test]
    fn selects_physical_wifi_ip_and_drops_surge_and_clash_tun_addresses() {
        // Surge-style TUN (198.18.0.1) alongside Wi-Fi (192.168.0.85)
        let surge_candidates = [
            IpAddr::from([198, 18, 0, 1]),
            IpAddr::from([192, 168, 0, 85]),
            IpAddr::from([169, 254, 10, 20]),
            IpAddr::from([127, 0, 0, 1]),
        ];
        assert_eq!(
            select_physical_v4_targets(&surge_candidates, Some(Ipv4Addr::new(198, 18, 0, 1))),
            vec![Ipv4Addr::new(192, 168, 0, 85)]
        );

        // Clash / Sing-box TUN (172.19.0.1) serving Fake-IP DNS alongside Wi-Fi (10.20.30.40)
        let clash_candidates = [
            IpAddr::from([172, 19, 0, 1]),
            IpAddr::from([10, 20, 30, 40]),
        ];
        assert_eq!(
            select_physical_v4_targets(&clash_candidates, Some(Ipv4Addr::new(172, 19, 0, 1))),
            vec![Ipv4Addr::new(10, 20, 30, 40)]
        );

        // Only one non-Fake-IP interface available: keep it rather than returning empty.
        let single_candidate = [IpAddr::from([172, 19, 0, 1])];
        assert_eq!(
            select_physical_v4_targets(&single_candidate, Some(Ipv4Addr::new(172, 19, 0, 1))),
            vec![Ipv4Addr::new(172, 19, 0, 1)]
        );
    }
}
