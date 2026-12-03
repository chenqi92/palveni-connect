//! Node configuration (TOML).
//!
//! ```toml
//! control_url = "https://connect.example.com"
//! data_dir = "/var/lib/palveni-node"
//! name = "home-nas"          # shown in the apps; defaults to the host name
//! port = 41641               # optional fixed UDP port, for a router port forward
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
    #[serde(default, rename = "service")]
    pub services: Vec<ServiceConfig>,
    #[serde(default)]
    pub lock: LockConfig,
    /// The control server's signing key (`palveni-connect key`). When set,
    /// enrollment fails unless the server presents exactly this key, so a
    /// man in the middle cannot slip in its own.
    pub server_key: Option<EndpointKey>,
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
                 node pins the server key it learns there"
            );
        }
        if let Some(name) = &self.name
            && !(1..=64).contains(&name.chars().count())
        {
            anyhow::bail!("name must be 1 to 64 characters");
        }
        if self.services.len() > MAX_SERVICES {
            anyhow::bail!("at most {MAX_SERVICES} services");
        }
        let mut ids = HashSet::new();
        for service in &self.services {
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
            let port = service
                .target
                .rsplit_once(':')
                .and_then(|(host, port)| (!host.is_empty()).then_some(port))
                .and_then(|port| port.parse::<u16>().ok());
            if port.is_none_or(|port| port == 0) {
                anyhow::bail!("service `{}`: target must be host:port", service.id);
            }
        }
        Ok(())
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

fn host_name() -> String {
    std::fs::read_to_string("/etc/hostname")
        .ok()
        .map(|name| name.trim().to_owned())
        .filter(|name| !name.is_empty() && name.chars().count() <= 64)
        .or_else(|| std::env::var("HOSTNAME").ok())
        .filter(|name| !name.is_empty() && name.chars().count() <= 64)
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
}
