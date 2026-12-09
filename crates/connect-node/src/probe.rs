//! Finds common media and file services on this machine, to add with one
//! key. Only this machine is probed (loopback and its own addresses), on a
//! short list of ports, and only when asked: nothing on the rest of the
//! network is scanned. No credentials are sent.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::net::TcpStream;
use tokio::time::timeout;

use crate::netinfo;

const CONNECT_TIMEOUT: Duration = Duration::from_millis(300);
const HTTP_TIMEOUT: Duration = Duration::from_millis(1500);

/// A port worth looking at: what usually listens there.
struct Known {
    port: u16,
    name: &'static str,
    kind: &'static str,
    /// Asked over plain HTTP to tell products apart.
    fingerprint: Option<&'static str>,
}

const KNOWN: &[Known] = &[
    Known {
        port: 4533,
        name: "Navidrome",
        kind: "subsonic",
        fingerprint: Some("/rest/ping.view?f=json&v=1.16.1&c=palveni-node"),
    },
    Known {
        port: 4040,
        name: "Subsonic",
        kind: "subsonic",
        fingerprint: Some("/rest/ping.view?f=json&v=1.16.1&c=palveni-node"),
    },
    Known {
        port: 8096,
        name: "Jellyfin",
        kind: "http",
        fingerprint: Some("/System/Info/Public"),
    },
    Known {
        port: 8920,
        name: "Jellyfin (HTTPS)",
        kind: "https",
        fingerprint: None,
    },
    Known {
        port: 32400,
        name: "Plex",
        kind: "http",
        fingerprint: Some("/identity"),
    },
    Known {
        port: 445,
        name: "SMB",
        kind: "smb",
        fingerprint: None,
    },
    Known {
        port: 5005,
        name: "WebDAV",
        kind: "webdav",
        fingerprint: None,
    },
    Known {
        port: 5006,
        name: "WebDAV (HTTPS)",
        kind: "https",
        fingerprint: None,
    },
    Known {
        port: 13378,
        name: "Audiobookshelf",
        kind: "http",
        fingerprint: None,
    },
    Known {
        port: 25600,
        name: "Komga",
        kind: "http",
        fingerprint: None,
    },
    Known {
        port: 8083,
        name: "calibre-web",
        kind: "http",
        fingerprint: None,
    },
    Known {
        port: 5666,
        name: "飞牛 fnOS",
        kind: "http",
        fingerprint: Some("/"),
    },
    Known {
        port: 5667,
        name: "飞牛 fnOS (HTTPS)",
        kind: "https",
        fingerprint: None,
    },
    Known {
        port: 8005,
        name: "飞牛影视",
        kind: "http",
        fingerprint: Some("/v"),
    },
    Known {
        port: 58091,
        name: "Songloft",
        kind: "songloft",
        fingerprint: Some("/"),
    },
];

/// A service found on this machine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Found {
    pub name: String,
    pub kind: String,
    pub target: String,
}

/// What a product's answer says it is, if it says.
fn identify(known: &Known, body: &str) -> String {
    let lower = body.to_ascii_lowercase();
    match known.port {
        4533 | 4040 if lower.contains("\"type\":\"navidrome\"") => "Navidrome".into(),
        4533 | 4040 if lower.contains("subsonic-response") => {
            if known.port == 4533 {
                "Navidrome".into()
            } else {
                "Subsonic".into()
            }
        }
        8096 if lower.contains("\"productname\":\"emby") => "Emby".into(),
        8096 if lower.contains("jellyfin") => "Jellyfin".into(),
        8096 if lower.contains("\"localaddresses\":") => "Emby".into(),
        8096 => "Jellyfin / Emby".into(),
        5666 if lower.contains("飞牛") || lower.contains("fnos") || lower.contains("trim-logo") => {
            "飞牛 fnOS".into()
        }
        8005 if lower.contains("飞牛影视") => "飞牛影视".into(),
        58091 if lower.contains("songloft") => "Songloft".into(),
        _ => known.name.into(),
    }
}

async fn open(addr: SocketAddr) -> bool {
    matches!(
        timeout(CONNECT_TIMEOUT, TcpStream::connect(addr)).await,
        Ok(Ok(_))
    )
}

fn target_of(addr: SocketAddr) -> String {
    match addr.ip() {
        IpAddr::V4(v4) if v4.is_loopback() => format!("127.0.0.1:{}", addr.port()),
        IpAddr::V6(v6) if v6.is_loopback() => format!("[::1]:{}", addr.port()),
        _ => addr.to_string(),
    }
}

async fn probe_one(known: &'static Known, hosts: Vec<IpAddr>) -> Option<Found> {
    for host in hosts {
        let addr = SocketAddr::new(host, known.port);
        if !open(addr).await {
            continue;
        }
        let mut name = known.name.to_owned();
        if let Some(path) = known.fingerprint {
            let client = reqwest::Client::builder()
                .timeout(HTTP_TIMEOUT)
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .ok()?;
            let url = format!("http://{}{path}", target_of(addr));
            if let Ok(response) = client.get(url).send().await
                && let Ok(body) = response.text().await
            {
                name = identify(known, &body.chars().take(4096).collect::<String>());
            }
        }
        return Some(Found {
            name,
            kind: known.kind.to_owned(),
            target: target_of(addr),
        });
    }
    None
}

/// Probes this machine; one finding per port.
pub async fn probe() -> Vec<Found> {
    let mut hosts = vec![
        IpAddr::V4(Ipv4Addr::LOCALHOST),
        IpAddr::V6(Ipv6Addr::LOCALHOST),
    ];
    hosts.extend(
        netinfo::primary_ips()
            .into_iter()
            .filter(|ip| netinfo::is_local_network(*ip, true)),
    );
    let tasks: Vec<_> = KNOWN
        .iter()
        .map(|known| tokio::spawn(probe_one(known, hosts.clone())))
        .collect();
    let mut found = Vec::new();
    for task in tasks {
        if let Ok(Some(service)) = task.await {
            found.push(service);
        }
    }
    found
}

/// Probes common media and file service ports on a single host the user
/// explicitly entered (for example a home NAS IP when the node runs on an
/// Android device). Does not scan any other host on the network.
pub async fn probe_host(host: &str) -> Result<Vec<Found>, String> {
    let trimmed = host.trim().trim_start_matches('[').trim_end_matches(']');
    if trimmed.is_empty()
        || trimmed.contains('/')
        || trimmed.contains(':') && trimmed.parse::<IpAddr>().is_err()
        || trimmed.chars().any(char::is_whitespace)
    {
        return Err("host must be an IP address or host name without port or path".to_owned());
    }
    let hosts: Vec<IpAddr> = if let Ok(ip) = trimmed.parse::<IpAddr>() {
        vec![ip]
    } else {
        let resolved = timeout(HTTP_TIMEOUT, tokio::net::lookup_host((trimmed, 80u16)))
            .await
            .map_err(|_| format!("timed out resolving `{trimmed}`"))?
            .map_err(|error| format!("cannot resolve `{trimmed}`: {error}"))?;
        let mut unique = Vec::new();
        for addr in resolved {
            if !unique.contains(&addr.ip()) {
                unique.push(addr.ip());
            }
        }
        if unique.is_empty() {
            return Err(format!("no addresses found for `{trimmed}`"));
        }
        unique
    };
    let tasks: Vec<_> = KNOWN
        .iter()
        .map(|known| tokio::spawn(probe_one(known, hosts.clone())))
        .collect();
    let mut found = Vec::new();
    for task in tasks {
        if let Ok(Some(service)) = task.await {
            found.push(service);
        }
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn products_are_told_apart() {
        let navidrome = &KNOWN[0];
        assert_eq!(
            identify(
                navidrome,
                r#"{"subsonic-response":{"status":"ok","type":"navidrome"}}"#
            ),
            "Navidrome"
        );
        let jellyfin = KNOWN.iter().find(|k| k.port == 8096).unwrap();
        assert_eq!(
            identify(jellyfin, r#"{"ProductName":"Jellyfin Server"}"#),
            "Jellyfin"
        );
        assert_eq!(
            identify(jellyfin, r#"{"ProductName":"Emby Server"}"#),
            "Emby"
        );
        assert_eq!(
            identify(
                jellyfin,
                r#"{"LocalAddresses":[],"RemoteAddresses":[],"ServerName":"keke","Version":"4.10.2.0"}"#
            ),
            "Emby"
        );
        assert_eq!(identify(jellyfin, "<html>"), "Jellyfin / Emby");

        let fnos = KNOWN.iter().find(|k| k.port == 5666).unwrap();
        assert_eq!(identify(fnos, "<title>飞牛 fnOS</title>"), "飞牛 fnOS");

        let fnvideo = KNOWN.iter().find(|k| k.port == 8005).unwrap();
        assert_eq!(identify(fnvideo, "<title>飞牛影视</title>"), "飞牛影视");

        let songloft = KNOWN.iter().find(|k| k.port == 58091).unwrap();
        assert_eq!(identify(songloft, "<title>Songloft</title>"), "Songloft");
    }

    #[tokio::test]
    async fn finds_a_service_on_this_machine() {
        // Something on a known port may or may not run here; the probe of a
        // port nobody listens on finds nothing, and the probe finishes fast.
        let started = std::time::Instant::now();
        let found = probe().await;
        assert!(started.elapsed() < Duration::from_secs(10));
        for service in found {
            assert!(crate::services::target_port(&service.target).is_some());
        }
    }
}
