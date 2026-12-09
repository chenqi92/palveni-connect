//! Node configuration (TOML).
//!
//! ```toml
//! control_url = "https://connect.example.com"
//! data_dir = "/var/lib/palveni-node"
//! name = "home-nas"          # shown in the apps; defaults to the host name
//! port = 41641               # optional fixed UDP port, for a router port forward
//! bind = []                  # optional host IPs to bind for direct UDP paths
//!
//! [[service]]
//! id = "navidrome"           # what apps ask for; letters, digits, '-', '_'
//! name = "Navidrome"
//! kind = "http"              # hint for apps: http, https, smb, webdav, subsonic, tcp
//! target = "127.0.0.1:4533"  # where this node forwards; never leaves the node
//!
//! [[service]]
//! id = "smb"
//! kind = "smb"
//! target = "192.168.1.10:445"
//! ```
//!
//! Only the listed targets are reachable through the node: a tunnel names a
//! service id, never an address, so the node is not an open proxy into the
//! home network.
//!
//! Optional node lock (see `palveni_connect_proto::cert`): with lock keys
//! listed, the node also requires a device certificate signed by one of them,
//! so even a compromised control server cannot open tunnels here. Usually
//! the owner's app sets the lock (see `crate::lock`); keys listed here are
//! local access and replace the lock whenever this list changes.
//!
//! ```toml
//! [lock]
//! keys = ["<lock public key, 64 hex characters>"]
//! revoked_devices = []       # device keys refused whatever they present
//! ```

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use palveni_connect_proto::api::ServiceInfo;
use palveni_connect_proto::{EndpointKey, is_valid_service_id};
use serde::Deserialize;

pub const MAX_SERVICES: usize = 64;
/// The control server the apps use by default, and its signing key.
pub const DEFAULT_CONTROL_URL: &str = "https://connect.palveni.com";
pub const DEFAULT_SERVER_KEY: &str =
    "80056095987ae92843531e29264996cd3f56d1da405c3369e61942b98930e87e";

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NodeConfig {
    pub control_url: String,
    /// Holds `node.key` (the node's identity), `node.json` (its credentials)
    /// and `lock.json` (its node lock).
    pub data_dir: PathBuf,
    pub name: Option<String>,
    /// UDP port for direct connections; 0 lets the system pick one.
    #[serde(default)]
    pub port: u16,
    /// Optional concrete host IP addresses to bind for direct UDP paths
    /// (instead of `0.0.0.0` / `[::]`). Useful on multi-homed hosts; when
    /// empty, virtual container bridges are filtered automatically.
    #[serde(default)]
    pub bind: Vec<std::net::IpAddr>,
    #[serde(default, rename = "service")]
    pub services: Vec<ServiceConfig>,
    #[serde(default)]
    pub lock: LockConfig,
    /// The control server's signing key (`palveni-connect key`). When set,
    /// enrollment fails unless the server presents exactly this key, so a
    /// man in the middle cannot slip in its own.
    pub server_key: Option<EndpointKey>,
    /// The node's web page (off by default).
    #[serde(default)]
    pub web: WebConfig,
    /// Release version checking and optional unattended self-update.
    #[serde(default)]
    pub update: UpdateConfig,
}

/// `[update]`: release checks and optional unattended idle self-update.
///
/// ```toml
/// [update]
/// auto = false          # when true, downloads, verifies SHA-256 and restarts when idle
/// check_hours = 6       # periodic version check interval in hours (0 = manual only)
/// ```
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateConfig {
    /// Automatically apply verified updates and restart when `tunnels == 0`.
    #[serde(default)]
    pub auto: bool,
    /// Background version check interval in hours (`0` disables background checks).
    #[serde(default = "default_update_check_hours")]
    pub check_hours: u64,
    /// Optional custom GitHub Releases `latest` API URL (HTTPS, or loopback in tests).
    #[serde(default)]
    pub api_url: Option<String>,
}

fn default_update_check_hours() -> u64 {
    6
}

impl Default for UpdateConfig {
    fn default() -> Self {
        Self {
            auto: false,
            check_hours: default_update_check_hours(),
            api_url: None,
        }
    }
}

impl UpdateConfig {
    pub fn from_env() -> anyhow::Result<Self> {
        let var = |name: &str| {
            std::env::var(name)
                .ok()
                .map(|value| value.trim().to_owned())
                .filter(|value| !value.is_empty())
        };
        let mut cfg = Self::default();
        if let Some(raw) = var("PALVENI_NODE_AUTO_UPDATE") {
            cfg.auto = matches!(
                raw.to_ascii_lowercase().as_str(),
                "1" | "true" | "yes" | "on"
            );
        }
        if let Some(raw) = var("PALVENI_NODE_UPDATE_CHECK_HOURS") {
            cfg.check_hours = raw.parse().map_err(|_| {
                anyhow::anyhow!("PALVENI_NODE_UPDATE_CHECK_HOURS must be an integer")
            })?;
        }
        if let Some(url) = var("PALVENI_NODE_RELEASE_URL") {
            cfg.api_url = Some(url);
        }
        Ok(cfg)
    }

    pub fn effective_api_url(&self) -> String {
        if let Some(env_url) = std::env::var("PALVENI_NODE_RELEASE_URL")
            .ok()
            .map(|v| v.trim().to_owned())
            .filter(|v| !v.is_empty())
        {
            return env_url;
        }
        self.api_url.clone().unwrap_or_else(|| {
            "https://api.github.com/repos/chenqi92/palveni-connect/releases/latest".to_owned()
        })
    }
}

/// `[web]`: the node's management page.
///
/// ```toml
/// [web]
/// enabled = false               # off unless turned on here or opened for a
///                               # while: palveni-node web open 1h
/// listen = ["127.0.0.1:7272"]   # loopback or home-network addresses only;
///                               # "lan" = every address, connections from
///                               # outside the home network dropped
/// hosts = ["nas.home.arpa"]     # host names the page may be opened by,
///                               # besides IP addresses, localhost and *.local
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WebConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_listen")]
    pub listen: Vec<String>,
    #[serde(default)]
    pub hosts: Vec<String>,
    /// Also accept the shared address space 100.64.0.0/10 (some overlay
    /// networks use it; so do some providers' NAT).
    #[serde(default)]
    pub allow_cgnat: bool,
}

fn default_listen() -> Vec<String> {
    vec!["127.0.0.1:7272".to_owned()]
}

impl Default for WebConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            listen: default_listen(),
            hosts: Vec::new(),
            allow_cgnat: false,
        }
    }
}

#[cfg(feature = "cli")]
impl WebConfig {
    /// Where to listen, checked: loopback or home-network addresses only.
    pub fn listens(&self) -> anyhow::Result<Vec<crate::web::Listen>> {
        self.listen
            .iter()
            .map(|entry| crate::web::Listen::parse(entry))
            .collect()
    }
}

impl WebConfig {
    /// `PALVENI_NODE_WEB`: `off`, `lan`, `lan:PORT` or addresses separated by
    /// commas (on); `PALVENI_NODE_WEB_HOSTS`: host names, by commas.
    pub fn from_env(web: Option<String>, hosts: Option<String>) -> Self {
        let mut config = Self::default();
        if let Some(web) = web {
            let web = web.trim();
            if !web.eq_ignore_ascii_case("off") && !web.is_empty() {
                config.enabled = true;
                config.listen = web.split(',').map(|s| s.trim().to_owned()).collect();
            }
        }
        if let Some(hosts) = hosts {
            config.hosts = hosts
                .split(',')
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty())
                .collect();
        }
        config
    }
}

/// The node lock; off while `keys` is empty.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LockConfig {
    #[serde(default)]
    pub keys: Vec<EndpointKey>,
    #[serde(default)]
    pub revoked_devices: Vec<EndpointKey>,
}

impl LockConfig {
    pub fn is_on(&self) -> bool {
        !self.keys.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServiceConfig {
    pub id: String,
    pub name: Option<String>,
    #[serde(default = "default_kind")]
    pub kind: String,
    /// `host:port` the node connects to for this service.
    pub target: String,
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

/// The checks the control server makes too (one bad service fails the
/// whole sync), plus distinct ids and a usable target.
pub fn validate_services(services: &[ServiceConfig]) -> anyhow::Result<()> {
    if services.len() > MAX_SERVICES {
        anyhow::bail!("at most {MAX_SERVICES} services");
    }
    let mut ids = HashSet::new();
    for service in services {
        if !is_valid_service_id(&service.id) {
            anyhow::bail!(
                "service id `{}` must be 1-32 lowercase letters, digits, '-' or '_'",
                service.id
            );
        }
        if !ids.insert(service.id.as_str()) {
            anyhow::bail!("service id `{}` is listed twice", service.id);
        }
        if service
            .name
            .as_ref()
            .is_some_and(|n| n.chars().count() > 64)
            || service.kind.chars().count() > 32
        {
            anyhow::bail!("service `{}`: name or kind too long", service.id);
        }
        if crate::services::target_port(&service.target).is_none() {
            anyhow::bail!("service `{}`: target must be host:port", service.id);
        }
    }
    Ok(())
}

fn default_kind() -> String {
    "tcp".to_owned()
}

impl ServiceConfig {
    pub fn info(&self) -> ServiceInfo {
        ServiceInfo {
            id: self.id.clone(),
            name: self.name.clone().unwrap_or_else(|| self.id.clone()),
            kind: self.kind.clone(),
        }
    }
}

impl NodeConfig {
    /// A configuration from the environment, for containers set up without
    /// a node.toml: `PALVENI_NODE_CONTROL_URL` (required),
    /// `PALVENI_NODE_DATA_DIR` (default `/data`), `PALVENI_NODE_NAME`,
    /// `PALVENI_NODE_PORT` and `PALVENI_NODE_SERVER_KEY`. `None` without a
    /// control URL.
    pub fn from_env() -> anyhow::Result<Option<Self>> {
        let var = |name: &str| {
            std::env::var(name)
                .ok()
                .map(|value| value.trim().to_owned())
                .filter(|value| !value.is_empty())
        };
        let Some(control_url) = var("PALVENI_NODE_CONTROL_URL") else {
            return Ok(None);
        };
        let config = Self {
            control_url,
            data_dir: var("PALVENI_NODE_DATA_DIR")
                .map_or_else(|| PathBuf::from("/data"), PathBuf::from),
            name: var("PALVENI_NODE_NAME"),
            port: var("PALVENI_NODE_PORT")
                .map(|port| port.parse())
                .transpose()
                .map_err(|_| anyhow::anyhow!("PALVENI_NODE_PORT must be a port number"))?
                .unwrap_or(0),
            bind: var("PALVENI_NODE_BIND")
                .map(|raw| {
                    raw.split(',')
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(|s| {
                            s.parse::<std::net::IpAddr>().map_err(|_| {
                                anyhow::anyhow!("PALVENI_NODE_BIND: `{s}` is not an IP address")
                            })
                        })
                        .collect::<anyhow::Result<Vec<_>>>()
                })
                .transpose()?
                .unwrap_or_default(),
            services: Vec::new(),
            lock: LockConfig::default(),
            server_key: var("PALVENI_NODE_SERVER_KEY")
                .map(|key| key.parse())
                .transpose()
                .map_err(|_| {
                    anyhow::anyhow!("PALVENI_NODE_SERVER_KEY must be 64 hex characters")
                })?,
            web: WebConfig::from_env(var("PALVENI_NODE_WEB"), var("PALVENI_NODE_WEB_HOSTS")),
            update: UpdateConfig::from_env()?,
        };
        config.validate()?;
        Ok(Some(config))
    }

    pub fn load(path: &Path) -> anyhow::Result<Self> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| anyhow::anyhow!("cannot read {}: {e}", path.display()))?;
        let config: Self = toml::from_str(&text)
            .map_err(|e| anyhow::anyhow!("invalid configuration {}: {e}", path.display()))?;
        config.validate()?;
        Ok(config)
    }

    pub fn validate(&self) -> anyhow::Result<()> {
        #[cfg(feature = "cli")]
        self.web
            .listens()
            .map_err(|error| anyhow::anyhow!("[web] listen: {error:#}"))?;
        if !secure_or_loopback(&self.control_url) {
            anyhow::bail!(
                "control_url must be https:// (plain http:// only to a loopback address): the \
                 node pins the server key it learns there"
            );
        }
        if let Some(name) = &self.name
            && !(1..=64).contains(&name.chars().count())
        {
            anyhow::bail!("name must be 1 to 64 characters");
        }
        for &ip in &self.bind {
            if ip.is_unspecified() || ip.is_multicast() {
                anyhow::bail!(
                    "bind address `{ip}` must be a concrete unicast host IP (leave bind empty for automatic selection)"
                );
            }
        }
        if let Some(api_url) = &self.update.api_url
            && !secure_or_loopback(api_url)
        {
            anyhow::bail!(
                "[update] api_url must be https:// (plain http:// only to a loopback address)"
            );
        }
        validate_services(&self.services)
    }

    pub fn key_path(&self) -> PathBuf {
        self.data_dir.join("node.key")
    }

    pub fn credentials_path(&self) -> PathBuf {
        self.data_dir.join("node.json")
    }

    /// The node lock's state (`crate::lock`).
    pub fn lock_path(&self) -> PathBuf {
        self.data_dir.join("lock.json")
    }

    pub fn display_name(&self) -> String {
        self.name.clone().unwrap_or_else(host_name)
    }
}

/// Where node.toml is looked for when none is named: the working directory,
/// then the platform's usual place.
pub fn default_config_paths() -> Vec<PathBuf> {
    let mut paths = vec![PathBuf::from("node.toml")];
    if cfg!(target_os = "macos") {
        if let Some(home) = std::env::var_os("HOME") {
            paths.push(
                PathBuf::from(home).join("Library/Application Support/Palveni Node/node.toml"),
            );
        }
    } else if cfg!(windows) {
        if let Some(base) = std::env::var_os("LOCALAPPDATA").or_else(|| std::env::var_os("APPDATA"))
        {
            paths.push(PathBuf::from(base).join("Palveni Node").join("node.toml"));
        }
    } else {
        paths.push(PathBuf::from("/etc/palveni-node/node.toml"));
    }
    paths
}

/// What a command prints, trimmed, if it runs.
fn command_output(program: &str, args: &[&str]) -> Option<String> {
    let output = std::process::Command::new(program)
        .args(args)
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

fn host_name() -> String {
    let usable = |name: &String| !name.is_empty() && name.chars().count() <= 64;
    // A Mac's own name ("Alice's Mac mini") reads better than its host name.
    let mac = if cfg!(target_os = "macos") {
        command_output("scutil", &["--get", "ComputerName"])
    } else {
        None
    };
    mac.filter(usable)
        .or_else(|| {
            std::fs::read_to_string("/etc/hostname")
                .ok()
                .map(|name| name.trim().to_owned())
        })
        .filter(usable)
        .or_else(|| std::env::var("COMPUTERNAME").ok())
        .filter(usable)
        .or_else(|| std::env::var("HOSTNAME").ok())
        .filter(usable)
        .or_else(|| command_output("hostname", &[]))
        .filter(usable)
        .unwrap_or_else(|| "palveni-node".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_validates_the_documented_example() {
        let text = r#"
            control_url = "https://connect.example.com"
            data_dir = "/var/lib/palveni-node"
            name = "home-nas"
            port = 41641
            [[service]]
            id = "navidrome"
            name = "Navidrome"
            kind = "http"
            target = "127.0.0.1:4533"
            [[service]]
            id = "smb"
            kind = "smb"
            target = "192.168.1.10:445"
        "#;
        let config: NodeConfig = toml::from_str(text).unwrap();
        config.validate().unwrap();
        assert_eq!(config.services[1].info().name, "smb");

        let mut bad = config.clone();
        bad.services[1].id = "navidrome".into();
        assert!(bad.validate().is_err());
        let mut bad = config.clone();
        bad.services[0].target = "127.0.0.1".into();
        assert!(bad.validate().is_err());
        let mut bad = config;
        bad.services[0].id = "Navi Drome".into();
        assert!(bad.validate().is_err());
    }

    #[test]
    fn validates_explicit_bind_addresses() {
        let text = r#"
            control_url = "https://connect.example.com"
            data_dir = "/var/lib/palveni-node"
            bind = ["192.168.1.10", "2408:8000::10"]
        "#;
        let mut config: NodeConfig = toml::from_str(text).unwrap();
        config.validate().unwrap();
        assert_eq!(config.bind.len(), 2);

        config.bind = vec!["0.0.0.0".parse().unwrap()];
        assert!(config.validate().is_err());

        config.bind = vec!["224.0.0.1".parse().unwrap()];
        assert!(config.validate().is_err());
    }
}
