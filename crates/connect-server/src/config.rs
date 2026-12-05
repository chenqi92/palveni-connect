//! Configuration file (TOML).
//!
//! ```toml
//! data_dir = "/var/lib/palveni-connect"
//!
//! [api]
//! bind = "127.0.0.1:7270"          # put a TLS reverse proxy in front of it
//! admin = false                     # remote administration API; off by default
//! web = false                       # web console at /admin (needs admin); off by default
//!
//! [relay.tls]                       # optional; enables HTTPS and QUIC address discovery
//! cert_path = "/etc/palveni-connect/fullchain.pem"
//! key_path = "/etc/palveni-connect/privkey.pem"
//!
//! [relay.signal]                    # connection setup and hole punching for everyone
//! http_bind = "0.0.0.0:3340"
//! https_bind = "0.0.0.0:3341"
//! quic_bind = "0.0.0.0:7842"
//! public_url = "https://signal.example.com:3341"
//!
//! [relay.data]                      # still off until an admin switches it on
//! http_bind = "0.0.0.0:3350"
//! https_bind = "0.0.0.0:3351"
//! public_url = "https://relay.example.com:3351"
//! bytes_per_second = 6250000        # per connection; the default (50 Mbit/s)
//!
//! [internal]                        # optional; the operator's own systems only
//! bind = "10.0.0.57:7271"
//! allow = ["10.0.0.0/24"]
//! ```

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use palveni_connect_proto::api::RelayTier;
use serde::Deserialize;

use crate::cidr::{Cidr, is_private_address};

/// Default per-client rate of the signal relay: enough for handshakes and
/// hole punching, far too little to stream media.
pub const DEFAULT_SIGNAL_BYTES_PER_SECOND: u32 = 8 * 1024;
pub const DEFAULT_SIGNAL_BURST_BYTES: u32 = 128 * 1024;
/// Default per-client rate of the data relay: 50 Mbit/s, plenty for
/// high-bitrate media, while a few heavy users cannot take a relay's whole
/// uplink. Short transfers may run faster for up to four seconds' worth.
pub const DEFAULT_DATA_BYTES_PER_SECOND: u32 = 50_000_000 / 8;
pub const DEFAULT_DATA_BURST_BYTES: u32 = 4 * DEFAULT_DATA_BYTES_PER_SECOND;
/// Configured rates below this are refused as mistakes.
pub const MIN_BYTES_PER_SECOND: u32 = 1024;

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// Holds `connect.sqlite3` and `server.key` (the grant signing key).
    pub data_dir: PathBuf,
    #[serde(default)]
    pub api: ApiConfig,
    #[serde(default)]
    pub relay: RelaysConfig,
    /// Other services whose sign-in tickets this server accepts.
    #[serde(default, rename = "identity_provider")]
    pub identity_providers: Vec<IdentityProvider>,
    /// The internal API for the operator's own systems (see
    /// [`InternalConfig`]). Without this section it is not served at all.
    #[serde(default)]
    pub internal: Option<InternalConfig>,
}

/// The internal API (`/internal/v1/*`): the operator's own website, on the
/// same private network, looks up and changes the accounts of its users and
/// reads the relay figures. It listens on its own address, separate from the
/// public API, and admits only peers in `allow`.
///
/// ```toml
/// [internal]
/// bind = "10.0.0.57:7271"     # an address on the private network
/// allow = ["10.0.0.0/24"]     # peers allowed to connect at all
/// ```
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InternalConfig {
    /// An address on the private network, or all addresses (`0.0.0.0`)
    /// inside a container whose port is published on such an address only.
    pub bind: SocketAddr,
    /// Address ranges allowed to connect, matched against the TCP peer
    /// address (never a forwarding header). Connections from anywhere else
    /// are closed before a byte is read. Private ranges only.
    pub allow: Vec<Cidr>,
}

impl InternalConfig {
    /// Whether a peer may connect.
    pub fn allows(&self, peer: std::net::IpAddr) -> bool {
        self.allow.iter().any(|range| range.contains(peer))
    }

    fn validate(&self) -> anyhow::Result<()> {
        if self.allow.is_empty() {
            anyhow::bail!("internal.allow must list the address ranges allowed to connect");
        }
        if let Some(range) = self.allow.iter().find(|range| !range.is_private()) {
            anyhow::bail!(
                "internal.allow: {range} is not a private range; the internal API is for the \
                 private network only (10.0.0.0/8, 172.16.0.0/12, 192.168.0.0/16, \
                 100.64.0.0/10, fc00::/7, loopback or link-local)"
            );
        }
        let ip = self.bind.ip();
        if !(ip.is_unspecified() || is_private_address(ip)) {
            anyhow::bail!(
                "internal.bind: {ip} is not an address on a private network; bind the internal \
                 API to the private network only"
            );
        }
        Ok(())
    }
}

/// A service whose users may sign in here with a ticket it signed.
///
/// ```toml
/// [[identity_provider]]
/// id = "primuse-ai"
/// public_key = "<64 hex characters, from the provider's key generator>"
/// allow_signup = true        # create an account on first sign-in
/// relay_from_ticket = true   # the ticket decides the data-relay mode
/// channel = "primuse"        # new accounts join this registration channel
/// # A provider that serves several apps: new accounts join their app's channel.
/// app_channels = { primuse = "primuse", viozi = "viozi" }
/// ```
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IdentityProvider {
    /// Name apps use when they present a ticket; also the default issuer.
    pub id: String,
    pub public_key: palveni_connect_proto::EndpointKey,
    /// The ticket's `iss`; defaults to `id`.
    pub issuer: Option<String>,
    /// The ticket's `aud`.
    #[serde(default = "default_audience")]
    pub audience: String,
    /// Create an account the first time an identity signs in. Without it,
    /// people sign in another way first and link the identity.
    #[serde(default)]
    pub allow_signup: bool,
    /// Take each account's data-relay mode from its latest ticket: a relay
    /// grant sets it to `on`, a ticket without one to `inherit`, so the
    /// account's channel decides. Accounts an administrator set to `off`
    /// stay off. Off (the default), tickets never change the mode: it is
    /// set by administrators or the internal API only, so a leaked ticket
    /// key can at most sign people in, never grant the data relay.
    #[serde(default)]
    pub relay_from_ticket: bool,
    /// The registration channel (by name) that accounts created through
    /// this provider join. They are created only while it accepts sign-ups
    /// (exists, enabled, sign-up on, below its account limit); existing
    /// accounts sign in either way.
    #[serde(default)]
    pub channel: Option<String>,
    /// Channels by app, for a provider whose tickets serve several apps:
    /// keyed by the ticket's `app` claim, the registration channel (by name)
    /// that a new account from a ticket for that app joins, with the same
    /// rules as `channel`. A ticket without an `app`, or for an app not
    /// listed, uses `channel`. Only new accounts are placed: existing ones
    /// stay in their channel whatever their next ticket says.
    #[serde(default)]
    pub app_channels: BTreeMap<String, String>,
}

/// The most characters of an `app_channels` key (a ticket's `app` claim).
pub const MAX_APP_CHARS: usize = 64;

fn default_audience() -> String {
    "palveni-connect".to_owned()
}

impl IdentityProvider {
    pub fn issuer(&self) -> &str {
        self.issuer.as_deref().unwrap_or(&self.id)
    }

    /// The registration channel (by name) a new account joins when its
    /// first ticket names `app`: the app's channel in `app_channels`,
    /// otherwise `channel`.
    pub fn channel_for(&self, app: Option<&str>) -> Option<&str> {
        app.and_then(|app| self.app_channels.get(app))
            .or(self.channel.as_ref())
            .map(String::as_str)
    }

    /// Every channel this provider names, `channel` first, each once.
    pub fn channel_names(&self) -> Vec<&str> {
        let mut names: Vec<&str> = Vec::new();
        for name in self
            .channel
            .iter()
            .chain(self.app_channels.values())
            .map(String::as_str)
        {
            if !names.contains(&name) {
                names.push(name);
            }
        }
        names
    }

    fn validate(&self) -> anyhow::Result<()> {
        let ok = (1..=32).contains(&self.id.len())
            && self
                .id
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
        if !ok {
            anyhow::bail!(
                "identity_provider id `{}` must be 1-32 lowercase letters, digits or '-'",
                self.id
            );
        }
        let valid_channel = |name: &str| {
            crate::store::channels::normalize_name(name).is_ok_and(|normalized| normalized == name)
        };
        if let Some(channel) = &self.channel
            && !valid_channel(channel)
        {
            anyhow::bail!(
                "identity_provider `{}`: channel `{channel}` must be 2-32 lowercase letters, \
                 digits or '-'",
                self.id
            );
        }
        for (app, channel) in &self.app_channels {
            let app_ok = (1..=MAX_APP_CHARS).contains(&app.chars().count())
                && app.bytes().all(|b| b.is_ascii_graphic());
            if !app_ok {
                anyhow::bail!(
                    "identity_provider `{}`: app_channels key `{app}` must be the ticket's app \
                     claim: 1-{MAX_APP_CHARS} visible ASCII characters",
                    self.id
                );
            }
            if !valid_channel(channel) {
                anyhow::bail!(
                    "identity_provider `{}`: app_channels.{app} = `{channel}` must be 2-32 \
                     lowercase letters, digits or '-'",
                    self.id
                );
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApiConfig {
    #[serde(default = "default_api_bind")]
    pub bind: SocketAddr,
    /// Serve the administration endpoints (`/v1/admin/*`). Off by default:
    /// administer the server with `palveni-connect console` and the other
    /// commands on the server itself, so nothing that can change settings,
    /// accounts or edges is reachable from the network.
    #[serde(default)]
    pub admin: bool,
    /// Serve the web console at `/admin` (needs `admin`). Off by default; the
    /// safest way to use it is through an SSH tunnel to a loopback-bound API.
    #[serde(default)]
    pub web: bool,
    /// Behind a reverse proxy: the header carrying the client address (for
    /// example `X-Forwarded-For`), used for rate limits and to tell whether
    /// a node's short code is typed on the node's network. Unset, the peer
    /// address is used (behind a proxy, every client would then look like
    /// the proxy). Set it only when the proxy overwrites or appends it.
    pub client_ip_header: Option<String>,
    /// Further proxies you run in front of that one (for example a relay
    /// host that forwards requests from another region). Their addresses
    /// are skipped from the end of `client_ip_header`, so rate limits and
    /// short codes see the client rather than the proxy. List only proxies
    /// you run: the first address from the end that is not one of them is
    /// the client.
    #[serde(default)]
    pub trusted_proxies: Vec<Cidr>,
}

impl Default for ApiConfig {
    fn default() -> Self {
        Self {
            bind: default_api_bind(),
            admin: false,
            web: false,
            client_ip_header: None,
            trusted_proxies: Vec::new(),
        }
    }
}

fn default_api_bind() -> SocketAddr {
    SocketAddr::from(([127, 0, 0, 1], 7270))
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RelaysConfig {
    /// Label in the relay directory; defaults to `local`. Edges use the name
    /// they were invited with instead.
    pub name: Option<String>,
    /// Region hint shown to apps, e.g. `central`; edges use the invitation's.
    pub region: Option<String>,
    pub tls: Option<TlsFiles>,
    /// Without it nobody can be reached across NAT unless a direct address works.
    pub signal: Option<RelayListener>,
    /// Without it the data relay can never be offered, whatever the settings say.
    pub data: Option<RelayListener>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TlsFiles {
    pub cert_path: PathBuf,
    pub key_path: PathBuf,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RelayListener {
    /// Plain HTTP. Serves the relay itself without TLS, or only the
    /// captive-portal probe when TLS is configured.
    pub http_bind: SocketAddr,
    /// HTTPS relay; required when `[relay.tls]` is set.
    pub https_bind: Option<SocketAddr>,
    /// QUIC address discovery (UDP); needs TLS. Lets endpoints learn their
    /// public address, which hole punching depends on.
    pub quic_bind: Option<SocketAddr>,
    /// URL endpoints dial. Defaults to `http://<bound address>`, which only
    /// makes sense for local testing.
    pub public_url: Option<String>,
    /// Bytes per second each connection may send through the relay (a
    /// relay keeps one connection per endpoint). Absent or `0` means the
    /// default: [`DEFAULT_SIGNAL_BYTES_PER_SECOND`] for the signal relay,
    /// [`DEFAULT_DATA_BYTES_PER_SECOND`] for the data relay. The data relay
    /// also takes `"unlimited"`.
    pub bytes_per_second: Option<RelayRate>,
    /// How far a connection may run ahead of the rate after a pause. Absent
    /// or `0` means the default: the tier's default with the default rate,
    /// otherwise four seconds' worth. Never less than one second's worth.
    pub burst_bytes: Option<u32>,
}

/// A per-connection rate: bytes per second, or `"unlimited"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RelayRate {
    BytesPerSecond(u32),
    Unlimited,
}

impl<'de> Deserialize<'de> for RelayRate {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visitor;

        impl serde::de::Visitor<'_> for Visitor {
            type Value = RelayRate;

            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a number of bytes per second or \"unlimited\"")
            }

            fn visit_u64<E: serde::de::Error>(self, value: u64) -> Result<RelayRate, E> {
                u32::try_from(value)
                    .map(RelayRate::BytesPerSecond)
                    .map_err(|_| E::custom("bytes_per_second is too large (at most 4294967295)"))
            }

            fn visit_i64<E: serde::de::Error>(self, value: i64) -> Result<RelayRate, E> {
                let value = u64::try_from(value)
                    .map_err(|_| E::custom("bytes_per_second cannot be negative"))?;
                self.visit_u64(value)
            }

            fn visit_str<E: serde::de::Error>(self, value: &str) -> Result<RelayRate, E> {
                if value.trim().eq_ignore_ascii_case("unlimited") {
                    Ok(RelayRate::Unlimited)
                } else {
                    Err(E::custom(
                        "bytes_per_second is a number of bytes per second or \"unlimited\"",
                    ))
                }
            }
        }

        deserializer.deserialize_any(Visitor)
    }
}

/// The limit a relay applies to each connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RateLimit {
    pub bytes_per_second: u32,
    pub burst_bytes: u32,
}

impl RelayListener {
    /// The per-connection limit this listener applies as a relay of `tier`;
    /// `None` means unlimited.
    pub fn rate_limit(&self, tier: RelayTier) -> Option<RateLimit> {
        let (default_rate, default_burst) = match tier {
            RelayTier::Signal => (DEFAULT_SIGNAL_BYTES_PER_SECOND, DEFAULT_SIGNAL_BURST_BYTES),
            RelayTier::Data => (DEFAULT_DATA_BYTES_PER_SECOND, DEFAULT_DATA_BURST_BYTES),
        };
        let rate = match self.bytes_per_second {
            Some(RelayRate::Unlimited) => return None,
            Some(RelayRate::BytesPerSecond(rate)) if rate > 0 => rate,
            _ => default_rate,
        };
        let burst = match self.burst_bytes {
            Some(burst) if burst > 0 => burst,
            _ if rate == default_rate => default_burst,
            _ => rate.saturating_mul(4),
        };
        Some(RateLimit {
            bytes_per_second: rate,
            burst_bytes: burst.max(rate),
        })
    }
}

/// Configuration of an edge relay (`palveni-connect edge`).
///
/// ```toml
/// data_dir = "/var/lib/palveni-edge"
/// control_url = "https://connect.example.com"
///
/// [relay.tls]
/// cert_path = "/etc/palveni-edge/fullchain.pem"
/// key_path = "/etc/palveni-edge/privkey.pem"
///
/// [relay.signal]
/// http_bind = "0.0.0.0:80"
/// https_bind = "0.0.0.0:443"
/// quic_bind = "0.0.0.0:7842"
/// public_url = "https://east1.relay.example.com"
///
/// [relay.data]
/// http_bind = "0.0.0.0:3350"
/// https_bind = "0.0.0.0:3351"
/// public_url = "https://east1.relay.example.com:3351"
/// bytes_per_second = 6250000      # per connection; the default (50 Mbit/s)
/// ```
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EdgeConfig {
    /// Holds `edge.json` (the edge's credentials after joining).
    pub data_dir: PathBuf,
    /// Base URL of the control server's API.
    pub control_url: String,
    #[serde(default)]
    pub relay: RelaysConfig,
}

impl EdgeConfig {
    pub fn load(path: &Path) -> anyhow::Result<Self> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| anyhow::anyhow!("cannot read {}: {e}", path.display()))?;
        let config: Self = toml::from_str(&text)
            .map_err(|e| anyhow::anyhow!("invalid configuration {}: {e}", path.display()))?;
        config.validate()?;
        Ok(config)
    }

    pub fn validate(&self) -> anyhow::Result<()> {
        if !secure_or_loopback(&self.control_url) {
            anyhow::bail!(
                "control_url must be https:// (plain http:// only to a loopback address): the \
                 edge's token and every admission answer travel over it"
            );
        }
        if self.relay.signal.is_none() && self.relay.data.is_none() {
            anyhow::bail!("an edge needs [relay.signal], [relay.data] or both");
        }
        validate_relays(&self.relay)
    }

    pub fn credentials_path(&self) -> PathBuf {
        self.data_dir.join("edge.json")
    }
}

/// `https://…`, or `http://` to a loopback host (local testing).
pub fn secure_or_loopback(url: &str) -> bool {
    if url.starts_with("https://") {
        return true;
    }
    let Some(rest) = url.strip_prefix("http://") else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host = match authority.strip_prefix('[') {
        Some(bracketed) => bracketed.split(']').next().unwrap_or_default(),
        None => authority
            .rsplit_once(':')
            .map_or(authority, |(host, _)| host),
    };
    host == "localhost"
        || host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
}

fn validate_relays(relays: &RelaysConfig) -> anyhow::Result<()> {
    for (name, listener) in [("signal", &relays.signal), ("data", &relays.data)] {
        let Some(listener) = listener else { continue };
        if relays.tls.is_some() && listener.https_bind.is_none() {
            anyhow::bail!("relay.{name}.https_bind is required when relay.tls is set");
        }
        if relays.tls.is_none() && listener.quic_bind.is_some() {
            anyhow::bail!("relay.{name}.quic_bind needs relay.tls");
        }
        if let Some(url) = &listener.public_url
            && !(url.starts_with("http://") || url.starts_with("https://"))
        {
            anyhow::bail!("relay.{name}.public_url must be an http(s) URL");
        }
        match listener.bytes_per_second {
            Some(RelayRate::Unlimited) if name == "signal" => anyhow::bail!(
                "relay.signal.bytes_per_second cannot be unlimited: every registered endpoint \
                 may use the signal relay, which is why it is slow"
            ),
            Some(RelayRate::BytesPerSecond(rate)) if rate > 0 && rate < MIN_BYTES_PER_SECOND => {
                anyhow::bail!(
                    "relay.{name}.bytes_per_second must be at least {MIN_BYTES_PER_SECOND} (or 0 \
                     for the default)"
                )
            }
            _ => {}
        }
        // Endpoints dial the advertised URL; an unspecified address is not one.
        let binds = [Some(listener.http_bind), listener.https_bind];
        if listener.public_url.is_none()
            && binds
                .iter()
                .flatten()
                .any(|addr| addr.ip().is_unspecified())
        {
            anyhow::bail!(
                "relay.{name}.public_url is required when the relay listens on all addresses: \
                 it is the URL apps and nodes dial"
            );
        }
    }
    Ok(())
}

impl Config {
    pub fn load(path: &Path) -> anyhow::Result<Self> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| anyhow::anyhow!("cannot read {}: {e}", path.display()))?;
        let config: Self = toml::from_str(&text)
            .map_err(|e| anyhow::anyhow!("invalid configuration {}: {e}", path.display()))?;
        config.validate()?;
        Ok(config)
    }

    pub fn validate(&self) -> anyhow::Result<()> {
        let mut ids = std::collections::HashSet::new();
        for provider in &self.identity_providers {
            provider.validate()?;
            if !ids.insert(provider.id.as_str()) {
                anyhow::bail!("identity_provider `{}` is listed twice", provider.id);
            }
        }
        if self.api.web && !self.api.admin {
            anyhow::bail!("api.web needs api.admin: the web console uses the administration API");
        }
        if let Some(header) = &self.api.client_ip_header {
            axum::http::HeaderName::try_from(header.as_str())
                .map_err(|_| anyhow::anyhow!("api.client_ip_header is not a header name"))?;
        }
        if !self.api.trusted_proxies.is_empty() && self.api.client_ip_header.is_none() {
            anyhow::bail!("api.trusted_proxies needs api.client_ip_header");
        }
        if let Some(internal) = &self.internal {
            internal.validate()?;
            if internal.bind == self.api.bind && internal.bind.port() != 0 {
                anyhow::bail!("internal.bind must differ from api.bind");
            }
        }
        validate_relays(&self.relay)
    }

    pub fn database_path(&self) -> PathBuf {
        self.data_dir.join("connect.sqlite3")
    }

    pub fn key_path(&self) -> PathBuf {
        self.data_dir.join("server.key")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_documented_example() {
        let text = r#"
            data_dir = "/var/lib/palveni-connect"
            [api]
            bind = "127.0.0.1:7270"
            [relay.tls]
            cert_path = "/etc/c.pem"
            key_path = "/etc/k.pem"
            [relay.signal]
            http_bind = "0.0.0.0:3340"
            https_bind = "0.0.0.0:3341"
            quic_bind = "0.0.0.0:7842"
            public_url = "https://signal.example.com:3341"
            [relay.data]
            http_bind = "0.0.0.0:3350"
            https_bind = "0.0.0.0:3351"
            public_url = "https://relay.example.com:3351"
        "#;
        let config: Config = toml::from_str(text).unwrap();
        config.validate().unwrap();
        assert!(config.relay.data.is_some());
        let minimal: Config = toml::from_str("data_dir = \"/tmp/x\"").unwrap();
        minimal.validate().unwrap();
        assert!(minimal.relay.signal.is_none());
        let unreachable: Config =
            toml::from_str("data_dir = \"/x\"\n[relay.signal]\nhttp_bind = \"0.0.0.0:3340\"")
                .unwrap();
        assert!(unreachable.validate().is_err());
        assert!(secure_or_loopback("https://connect.example.com"));
        assert!(secure_or_loopback("http://127.0.0.1:7270"));
        assert!(secure_or_loopback("http://[::1]:7270/"));
        assert!(secure_or_loopback("http://localhost"));
        assert!(!secure_or_loopback("http://connect.example.com"));
        assert!(!secure_or_loopback("http://10.0.0.2:7270"));
        assert!(toml::from_str::<Config>("data_dir = \"/x\"\nunknown = 1").is_err());
    }

    #[test]
    fn identity_providers_name_a_valid_channel() {
        let key = "7aa95f00ab307937e2086d7a1f4e3c87228ac932a670ec8e6d9102e601467fe2";
        let with = |channel: &str| {
            format!(
                "data_dir = \"/x\"\n[[identity_provider]]\nid = \"primuse-ai\"\n\
                 public_key = \"{key}\"\nchannel = \"{channel}\""
            )
        };
        let config: Config = toml::from_str(&with("primuse")).unwrap();
        config.validate().unwrap();
        assert_eq!(
            config.identity_providers[0].channel.as_deref(),
            Some("primuse")
        );
        for bad in ["Primuse", "x", "has space", "ch_1"] {
            let config: Config = toml::from_str(&with(bad)).unwrap();
            assert!(config.validate().is_err(), "{bad}");
        }
        // Tickets leave the relay mode alone unless asked to.
        let config: Config = toml::from_str(&with("primuse")).unwrap();
        assert!(!config.identity_providers[0].relay_from_ticket);
        assert!(config.identity_providers[0].app_channels.is_empty());
    }

    #[test]
    fn identity_providers_map_apps_to_channels() {
        let key = "7aa95f00ab307937e2086d7a1f4e3c87228ac932a670ec8e6d9102e601467fe2";
        let with = |lines: &str| -> anyhow::Result<Config> {
            let config: Config = toml::from_str(&format!(
                "data_dir = \"/x\"\n[[identity_provider]]\nid = \"primuse-ai\"\n\
                 public_key = \"{key}\"\nallow_signup = true\n{lines}"
            ))?;
            config.validate()?;
            Ok(config)
        };
        let config = with(
            "channel = \"primuse\"\n\
             app_channels = { primuse = \"primuse\", viozi = \"viozi\", lineby = \"lineby\" }",
        )
        .unwrap();
        let provider = &config.identity_providers[0];
        assert_eq!(provider.channel_for(Some("viozi")), Some("viozi"));
        assert_eq!(provider.channel_for(Some("lineby")), Some("lineby"));
        // An app that is not listed, or no app at all: `channel`.
        assert_eq!(provider.channel_for(Some("other")), Some("primuse"));
        assert_eq!(provider.channel_for(None), Some("primuse"));
        assert_eq!(provider.channel_names(), ["primuse", "lineby", "viozi"]);

        // Without `channel`, unlisted apps join no channel.
        let config = with("app_channels = { viozi = \"viozi\" }").unwrap();
        let provider = &config.identity_providers[0];
        assert_eq!(provider.channel_for(Some("viozi")), Some("viozi"));
        assert_eq!(provider.channel_for(Some("primuse")), None);
        assert_eq!(provider.channel_for(None), None);
        // The table form works as well, and app ids keep their case.
        let config =
            with("[identity_provider.app_channels]\n\"com.example.App\" = \"apps\"").unwrap();
        let provider = &config.identity_providers[0];
        assert_eq!(provider.channel_for(Some("com.example.App")), Some("apps"));
        assert_eq!(provider.channel_for(Some("com.example.app")), None);

        for bad in [
            "app_channels = { viozi = \"Viozi\" }",
            "app_channels = { viozi = \"v\" }",
            "app_channels = { viozi = \"ch_1\" }",
            "app_channels = { \"\" = \"viozi\" }",
            "app_channels = { \"has space\" = \"viozi\" }",
            "app_channels = { viozi = 3 }",
            "app_channels = [\"viozi\"]",
        ] {
            assert!(with(bad).is_err(), "{bad}");
        }
        let long = "a".repeat(MAX_APP_CHARS);
        assert!(with(&format!("app_channels = {{ {long} = \"viozi\" }}")).is_ok());
        assert!(with(&format!("app_channels = {{ {long}a = \"viozi\" }}")).is_err());
    }

    /// `deploy/*.toml` with the optional lines this change documents
    /// switched on.
    fn uncommented(text: &str, prefixes: &[&str]) -> String {
        text.lines()
            .map(|line| match line.strip_prefix("# ") {
                Some(rest) if prefixes.iter().any(|prefix| rest.starts_with(prefix)) => rest,
                _ => line,
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn the_deploy_examples_are_valid() {
        let connect = include_str!("../../../deploy/connect.toml");
        let edge = include_str!("../../../deploy/edge.toml");
        let as_is: Config = toml::from_str(connect).unwrap();
        as_is.validate().unwrap();
        assert!(as_is.internal.is_none());
        let options = [
            "bytes_per_second",
            "burst_bytes",
            "[internal]",
            "bind =",
            "allow =",
        ];
        let switched_on: Config = toml::from_str(&uncommented(connect, &options)).unwrap();
        switched_on.validate().unwrap();
        let internal = switched_on.internal.unwrap();
        assert!(internal.allows("10.0.0.12".parse().unwrap()));
        assert!(!internal.allows("192.0.2.1".parse().unwrap()));
        let data = switched_on.relay.data.unwrap();
        assert_eq!(
            data.rate_limit(RelayTier::Data),
            Some(RateLimit {
                bytes_per_second: DEFAULT_DATA_BYTES_PER_SECOND,
                burst_bytes: DEFAULT_DATA_BURST_BYTES
            })
        );
        for text in [edge.to_owned(), uncommented(edge, &options)] {
            let config: EdgeConfig = toml::from_str(&text).unwrap();
            config.validate().unwrap();
        }
    }

    fn internal(section: &str) -> anyhow::Result<Config> {
        let config: Config = toml::from_str(&format!("data_dir = \"/x\"\n{section}"))?;
        config.validate()?;
        Ok(config)
    }

    #[test]
    fn the_internal_api_needs_its_section_and_private_ranges() {
        assert!(internal("").unwrap().internal.is_none());
        let config = internal(
            "[internal]\nbind = \"10.0.0.57:7271\"\nallow = [\"10.0.0.0/24\", \"fd00::/8\"]",
        )
        .unwrap();
        let section = config.internal.unwrap();
        assert!(section.allows("10.0.0.8".parse().unwrap()));
        assert!(section.allows("::ffff:10.0.0.8".parse().unwrap()));
        assert!(!section.allows("10.0.1.8".parse().unwrap()));
        assert!(!section.allows("203.0.113.8".parse().unwrap()));
        // Inside a container: all addresses, published on a private one.
        internal("[internal]\nbind = \"0.0.0.0:7271\"\nallow = [\"10.0.0.12\"]").unwrap();
        for bad in [
            "[internal]\nbind = \"10.0.0.57:7271\"\nallow = []",
            "[internal]\nbind = \"10.0.0.57:7271\"",
            "[internal]\nbind = \"10.0.0.57:7271\"\nallow = [\"0.0.0.0/0\"]",
            "[internal]\nbind = \"10.0.0.57:7271\"\nallow = [\"203.0.113.0/24\"]",
            "[internal]\nbind = \"10.0.0.57:7271\"\nallow = [\"not a range\"]",
            "[internal]\nbind = \"203.0.113.5:7271\"\nallow = [\"10.0.0.0/24\"]",
            "[internal]\nbind = \"127.0.0.1:7270\"\nallow = [\"127.0.0.1\"]",
            "[internal]\nbind = \"10.0.0.57:7271\"\nallow = [\"10.0.0.0/24\"]\ncors = true",
        ] {
            assert!(internal(bad).is_err(), "{bad}");
        }
    }

    fn relay(lines: &str) -> anyhow::Result<RelayListener> {
        let config: Config = toml::from_str(&format!(
            "data_dir = \"/x\"\n[relay.data]\nhttp_bind = \"127.0.0.1:3350\"\n{lines}\n\
             [relay.signal]\nhttp_bind = \"127.0.0.1:3340\"\n{lines}"
        ))?;
        config.validate()?;
        config
            .relay
            .data
            .ok_or_else(|| anyhow::anyhow!("no data relay"))
    }

    #[test]
    fn relays_limit_each_connection_by_default() {
        let limit = |bytes_per_second, burst_bytes| RateLimit {
            bytes_per_second,
            burst_bytes,
        };
        // Absent or 0: the tier's default, 50 Mbit/s for the data relay and
        // 8 KiB/s (unchanged) for the signal relay.
        for lines in [
            "",
            "bytes_per_second = 0",
            "bytes_per_second = 0\nburst_bytes = 0",
        ] {
            let listener = relay(lines).unwrap();
            assert_eq!(
                listener.rate_limit(RelayTier::Data),
                Some(limit(6_250_000, 25_000_000)),
                "{lines}"
            );
            assert_eq!(
                listener.rate_limit(RelayTier::Signal),
                Some(limit(8 * 1024, 128 * 1024)),
                "{lines}"
            );
        }
        let custom = relay("bytes_per_second = 1250000").unwrap();
        assert_eq!(
            custom.rate_limit(RelayTier::Data),
            Some(limit(1_250_000, 5_000_000))
        );
        let with_burst = relay("bytes_per_second = 1250000\nburst_bytes = 100").unwrap();
        assert_eq!(
            with_burst.rate_limit(RelayTier::Data),
            Some(limit(1_250_000, 1_250_000)),
            "a burst is at least one second's worth"
        );
        let burst_only = relay("burst_bytes = 50000000").unwrap();
        assert_eq!(
            burst_only.rate_limit(RelayTier::Data),
            Some(limit(6_250_000, 50_000_000))
        );

        // "unlimited" only for the data relay.
        let data_only = |lines: &str| -> anyhow::Result<Config> {
            let config: Config = toml::from_str(&format!(
                "data_dir = \"/x\"\n[relay.data]\nhttp_bind = \"127.0.0.1:3350\"\n{lines}"
            ))?;
            config.validate()?;
            Ok(config)
        };
        let unlimited = data_only("bytes_per_second = \"unlimited\"").unwrap();
        assert_eq!(
            unlimited.relay.data.unwrap().rate_limit(RelayTier::Data),
            None
        );
        assert!(relay("bytes_per_second = \"unlimited\"").is_err());
        for bad in [
            "bytes_per_second = 100",
            "bytes_per_second = -1",
            "bytes_per_second = \"fast\"",
            "bytes_per_second = 5000000000",
        ] {
            assert!(data_only(bad).is_err(), "{bad}");
        }

        // An edge's data relay takes the same settings.
        let edge: EdgeConfig = toml::from_str(
            "data_dir = \"/x\"\ncontrol_url = \"https://connect.example.com\"\n\
             [relay.data]\nhttp_bind = \"127.0.0.1:3350\"\nbytes_per_second = 2500000",
        )
        .unwrap();
        edge.validate().unwrap();
        assert_eq!(
            edge.relay.data.unwrap().rate_limit(RelayTier::Data),
            Some(limit(2_500_000, 10_000_000))
        );
    }
}
