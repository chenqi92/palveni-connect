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
//! [relay.data]                      # full bandwidth; still off until an admin switches it on
//! http_bind = "0.0.0.0:3350"
//! https_bind = "0.0.0.0:3351"
//! public_url = "https://relay.example.com:3351"
//! ```

use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use serde::Deserialize;

/// Default per-client rate of the signal relay: enough for handshakes and
/// hole punching, far too little to stream media.
pub const DEFAULT_SIGNAL_BYTES_PER_SECOND: u32 = 8 * 1024;
pub const DEFAULT_SIGNAL_BURST_BYTES: u32 = 128 * 1024;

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
    /// stay off.
    #[serde(default)]
    pub relay_from_ticket: bool,
    /// The registration channel (by name) that accounts created through
    /// this provider join. They are created only while it accepts sign-ups
    /// (exists, enabled, sign-up on, below its account limit); existing
    /// accounts sign in either way.
    #[serde(default)]
    pub channel: Option<String>,
}

fn default_audience() -> String {
    "palveni-connect".to_owned()
}

impl IdentityProvider {
    pub fn issuer(&self) -> &str {
        self.issuer.as_deref().unwrap_or(&self.id)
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
    /// example `X-Forwarded-For`), used for rate limits. Unset, the peer
    /// address is used. Set it only when the proxy overwrites or appends it.
    pub client_ip_header: Option<String>,
}

impl Default for ApiConfig {
    fn default() -> Self {
        Self {
            bind: default_api_bind(),
            admin: false,
            web: false,
            client_ip_header: None,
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
    /// Per-client receive rate; `0` means unlimited. Signal relays default to
    /// [`DEFAULT_SIGNAL_BYTES_PER_SECOND`], data relays to unlimited.
    pub bytes_per_second: Option<u32>,
    pub burst_bytes: Option<u32>,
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
            let ok = (1..=32).contains(&provider.id.len())
                && provider
                    .id
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
            if !ok {
                anyhow::bail!(
                    "identity_provider id `{}` must be 1-32 lowercase letters, digits or '-'",
                    provider.id
                );
            }
            if !ids.insert(provider.id.as_str()) {
                anyhow::bail!("identity_provider `{}` is listed twice", provider.id);
            }
            if let Some(channel) = &provider.channel
                && !crate::store::channels::normalize_name(channel)
                    .is_ok_and(|normalized| &normalized == channel)
            {
                anyhow::bail!(
                    "identity_provider `{}`: channel `{channel}` must be 2-32 lowercase letters, \
                     digits or '-'",
                    provider.id
                );
            }
        }
        if self.api.web && !self.api.admin {
            anyhow::bail!("api.web needs api.admin: the web console uses the administration API");
        }
        if let Some(header) = &self.api.client_ip_header {
            axum::http::HeaderName::try_from(header.as_str())
                .map_err(|_| anyhow::anyhow!("api.client_ip_header is not a header name"))?;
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
    }
}
