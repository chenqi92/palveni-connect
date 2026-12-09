//! The services a node offers.
//!
//! Two lists, merged: the `[[service]]` entries written by hand in
//! node.toml, which commands never change, and the services added with
//! `palveni-node service …`, `paln` or the web page, kept in `services.json`
//! in the data directory. Docker mounts node.toml read-only and a system
//! install keeps it under `/etc`, so the data directory is the one place
//! every installation can write; the node lock works the same way
//! (`[lock]` in node.toml, `lock.json` beside the credentials).
//!
//! A running node picks up a change to either file within a few seconds
//! ([`ServiceSource::changed`]), and syncs it to the control server at once,
//! so the owner's apps and the people a node is shared with see a new name
//! without the node restarting.
//!
//! Service ids are what grants and shares name, so an id never changes once
//! given: renaming changes the name only. The ids of removed services are
//! remembered and not handed out again on their own, so a share that named
//! an old service does not quietly cover a new one that happens to get the
//! same id.

use std::collections::HashSet;
use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use anyhow::Context as _;
use palveni_connect_proto::{is_valid_service_id, write_private_file};
use serde::{Deserialize, Serialize};

use crate::config::{MAX_SERVICES, NodeConfig, ServiceConfig};

/// Removed ids remembered so they are not handed out again on their own.
pub const MAX_RETIRED_IDS: usize = 256;
/// Longest generated id stem, leaving room for a `-2` style suffix.
const ID_STEM: usize = 24;
pub const MAX_NAME_CHARS: usize = 64;
pub const MAX_KIND_CHARS: usize = 32;

/// Why a change to the services was refused. `code()` is stable, for the
/// terminal and web interfaces to show in their own language.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ServiceError {
    #[error("no service is called `{0}`")]
    NotFound(String),
    #[error(
        "`{0}` is written in node.toml; change it there (where node.toml is mounted read-only, \
         on the host)"
    )]
    InNodeToml(String),
    #[error("a service is already called `{0}`")]
    NameTaken(String),
    #[error("the id `{0}` is taken")]
    IdTaken(String),
    #[error("at most {MAX_SERVICES} services")]
    TooMany,
    #[error("{0}")]
    Invalid(String),
    #[error("{0}")]
    Refused(String),
}

impl ServiceError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::NotFound(_) => "not_found",
            Self::InNodeToml(_) => "in_node_toml",
            Self::NameTaken(_) => "name_taken",
            Self::IdTaken(_) => "id_taken",
            Self::TooMany => "too_many",
            Self::Invalid(_) => "invalid",
            Self::Refused(_) => "refused",
        }
    }
}

/// A service added by a command, as `services.json` keeps it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManagedService {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub target: String,
    #[serde(default)]
    pub added_at: u64,
}

impl ManagedService {
    pub fn config(&self) -> ServiceConfig {
        ServiceConfig {
            id: self.id.clone(),
            name: Some(self.name.clone()),
            kind: self.kind.clone(),
            target: self.target.clone(),
        }
    }
}

/// `services.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServicesFile {
    #[serde(default = "file_version")]
    pub version: u32,
    /// Goes up with every change.
    #[serde(default)]
    pub revision: u64,
    #[serde(default)]
    pub services: Vec<ManagedService>,
    /// Ids of removed services, oldest first.
    #[serde(default)]
    pub retired_ids: Vec<String>,
}

fn file_version() -> u32 {
    1
}

impl ServicesFile {
    pub fn load(path: &Path) -> anyhow::Result<Self> {
        match std::fs::read(path) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .with_context(|| format!("{} is not a services file", path.display())),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Self {
                version: file_version(),
                ..Self::default()
            }),
            Err(error) => Err(error).with_context(|| format!("cannot read {}", path.display())),
        }
    }

    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        write_private_file(path, &serde_json::to_vec_pretty(self)?)
            .with_context(|| format!("cannot write {}", path.display()))
    }
}

/// Where a service comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    /// `[[service]]` in node.toml.
    Config,
    /// Added by a command (`services.json`).
    Managed,
}

/// One entry of the merged list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListedService {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub target: String,
    pub source: Source,
    /// A managed service that does not apply: node.toml has one with the
    /// same id or name, or the node already offers the most it may.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub shadowed: bool,
}

/// A service to add.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewService {
    pub name: String,
    pub target: String,
    /// Guessed from the target's port when left out.
    #[serde(default)]
    pub kind: Option<String>,
    /// Generated from the name (or the kind) when left out.
    #[serde(default)]
    pub id: Option<String>,
}

/// Changes to an existing service; `None` keeps the current value.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServicePatch {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub target: Option<String>,
    #[serde(default)]
    pub kind: Option<String>,
}

/// How names compare: surrounding blanks ignored, case-insensitive.
pub fn name_key(name: &str) -> String {
    name.trim().to_lowercase()
}

/// Trims a name and checks it: 1 to 64 characters, no control characters.
pub fn check_name(name: &str) -> Result<String, ServiceError> {
    let name = name.trim();
    let count = name.chars().count();
    if count == 0 {
        return Err(ServiceError::Invalid("the name is empty".into()));
    }
    if count > MAX_NAME_CHARS {
        return Err(ServiceError::Invalid(format!(
            "the name is longer than {MAX_NAME_CHARS} characters"
        )));
    }
    if name.chars().any(char::is_control) {
        return Err(ServiceError::Invalid(
            "the name contains control characters".into(),
        ));
    }
    Ok(name.to_owned())
}

/// A kind is a hint for apps (`http`, `https`, `smb`, `webdav`, `subsonic`,
/// `tcp`…): 1 to 32 lowercase letters, digits, `-`, `_`, `.` or `+`.
pub fn check_kind(kind: &str) -> Result<String, ServiceError> {
    let kind = kind.trim();
    let ok = (1..=MAX_KIND_CHARS).contains(&kind.len())
        && kind
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"-_.+".contains(&b));
    if ok {
        Ok(kind.to_owned())
    } else {
        Err(ServiceError::Invalid(format!(
            "the kind `{kind}` must be 1-32 lowercase letters, digits, '-', '_', '.' or '+'"
        )))
    }
}

/// `host:port` with a port other than 0; `[v6]:port` for IPv6 addresses.
pub fn check_target(target: &str) -> Result<String, ServiceError> {
    let target = target.trim();
    if target_port(target).is_none() || target.chars().any(|c| c.is_whitespace() || c == '/') {
        return Err(ServiceError::Invalid(format!(
            "the target `{target}` must be host:port"
        )));
    }
    Ok(target.to_owned())
}

/// The port of a `host:port` target, if it has a host and a port above 0.
pub fn target_port(target: &str) -> Option<u16> {
    target
        .rsplit_once(':')
        .and_then(|(host, port)| (!host.is_empty() && host != "[]").then_some(port))
        .and_then(|port| port.parse::<u16>().ok())
        .filter(|port| *port != 0)
}

/// A kind for well-known ports, `tcp` otherwise.
pub fn guess_kind(target: &str) -> &'static str {
    match target_port(target) {
        Some(445) => "smb",
        Some(4533 | 4040) => "subsonic",
        Some(5005) => "webdav",
        Some(5006 | 8920) => "https",
        Some(80 | 8080 | 8096 | 32400 | 13378 | 25600 | 8083) => "http",
        Some(443) => "https",
        _ => "tcp",
    }
}

/// The ASCII letters and digits of `text`, lowercase, other runs as one
/// `-`; at most [`ID_STEM`] characters.
fn slug(text: &str) -> String {
    let mut out = String::new();
    for ch in text.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
        if out.len() >= ID_STEM {
            break;
        }
    }
    out.trim_end_matches('-').to_owned()
}

/// An id for a new service: from the name's letters and digits, else from
/// the kind (a name in Chinese gets `subsonic`, `smb-2`…), else `svc`; with
/// a number added until `taken` says no.
pub fn generate_id(name: &str, kind: &str, taken: impl Fn(&str) -> bool) -> String {
    let stem = [slug(name), slug(kind)]
        .into_iter()
        .find(|stem| is_valid_service_id(stem))
        .unwrap_or_else(|| "svc".to_owned());
    if !taken(&stem) {
        return stem;
    }
    (2u32..)
        .map(|n| format!("{stem}-{n}"))
        .find(|id| !taken(id))
        .unwrap_or(stem)
}

/// The services of node.toml and `services.json`, merged.
#[derive(Debug, Clone)]
pub struct Registry {
    config: Vec<ServiceConfig>,
    pub file: ServicesFile,
}

fn display_name(service: &ServiceConfig) -> &str {
    service.name.as_deref().unwrap_or(&service.id)
}

impl Registry {
    pub fn new(config: Vec<ServiceConfig>, file: ServicesFile) -> Self {
        Self { config, file }
    }

    /// Every service, node.toml's first, with what is shadowed marked.
    pub fn list(&self) -> Vec<ListedService> {
        let mut ids: HashSet<String> = HashSet::new();
        let mut names: HashSet<String> = HashSet::new();
        let mut out = Vec::new();
        for service in &self.config {
            ids.insert(service.id.clone());
            names.insert(name_key(display_name(service)));
            out.push(ListedService {
                id: service.id.clone(),
                name: display_name(service).to_owned(),
                kind: service.kind.clone(),
                target: service.target.clone(),
                source: Source::Config,
                shadowed: false,
            });
        }
        let mut applied = self.config.len();
        for service in &self.file.services {
            let shadowed = ids.contains(&service.id)
                || names.contains(&name_key(&service.name))
                || applied >= MAX_SERVICES;
            if !shadowed {
                applied += 1;
                ids.insert(service.id.clone());
                names.insert(name_key(&service.name));
            }
            out.push(ListedService {
                id: service.id.clone(),
                name: service.name.clone(),
                kind: service.kind.clone(),
                target: service.target.clone(),
                source: Source::Managed,
                shadowed,
            });
        }
        out
    }

    /// What the node offers: node.toml's services and the managed ones that
    /// are not shadowed.
    pub fn effective(&self) -> Vec<ServiceConfig> {
        let shadowed: HashSet<String> = self
            .list()
            .into_iter()
            .filter(|listed| listed.shadowed)
            .map(|listed| listed.id)
            .collect();
        self.config
            .iter()
            .cloned()
            .chain(
                self.file
                    .services
                    .iter()
                    .filter(|service| !shadowed.contains(&service.id))
                    .map(ManagedService::config),
            )
            .collect()
    }

    /// By id first, then by name.
    pub fn find(&self, id_or_name: &str) -> Option<ListedService> {
        let list = self.list();
        let wanted = id_or_name.trim();
        list.iter()
            .find(|listed| listed.id == wanted && !listed.shadowed)
            .or_else(|| list.iter().find(|listed| listed.id == wanted))
            .or_else(|| {
                let key = name_key(wanted);
                list.iter().find(|listed| name_key(&listed.name) == key)
            })
            .cloned()
    }

    fn id_in_use(&self, id: &str) -> bool {
        self.config.iter().any(|service| service.id == id)
            || self.file.services.iter().any(|service| service.id == id)
    }

    fn name_in_use(&self, name: &str, except_id: Option<&str>) -> bool {
        let key = name_key(name);
        self.config
            .iter()
            .any(|service| name_key(display_name(service)) == key)
            || self.file.services.iter().any(|service| {
                Some(service.id.as_str()) != except_id && name_key(&service.name) == key
            })
    }

    /// Adds a managed service and returns it.
    pub fn add(&mut self, new: NewService, now: u64) -> Result<ManagedService, ServiceError> {
        let name = check_name(&new.name)?;
        let target = check_target(&new.target)?;
        let kind = check_kind(new.kind.as_deref().unwrap_or_else(|| guess_kind(&target)))?;
        if self.name_in_use(&name, None) {
            return Err(ServiceError::NameTaken(name));
        }
        if self.list().iter().filter(|listed| !listed.shadowed).count() >= MAX_SERVICES {
            return Err(ServiceError::TooMany);
        }
        let id = match new.id.map(|id| id.trim().to_owned()) {
            Some(id) => {
                if !is_valid_service_id(&id) {
                    return Err(ServiceError::Invalid(format!(
                        "the id `{id}` must be 1-32 lowercase letters, digits, '-' or '_'"
                    )));
                }
                if self.id_in_use(&id) {
                    return Err(ServiceError::IdTaken(id));
                }
                // Chosen on purpose: an id used before may be used again.
                self.file.retired_ids.retain(|retired| *retired != id);
                id
            }
            None => generate_id(&name, &kind, |id| {
                self.id_in_use(id) || self.file.retired_ids.iter().any(|retired| retired == id)
            }),
        };
        let service = ManagedService {
            id,
            name,
            kind,
            target,
            added_at: now,
        };
        self.file.services.push(service.clone());
        Ok(service)
    }

    fn managed_index(&self, id_or_name: &str) -> Result<usize, ServiceError> {
        let listed = self
            .find(id_or_name)
            .ok_or_else(|| ServiceError::NotFound(id_or_name.trim().to_owned()))?;
        if listed.source == Source::Config {
            return Err(ServiceError::InNodeToml(listed.name));
        }
        self.file
            .services
            .iter()
            .position(|service| service.id == listed.id)
            .ok_or_else(|| ServiceError::NotFound(id_or_name.trim().to_owned()))
    }

    /// Renames, retargets or re-kinds a managed service; its id stays.
    pub fn update(
        &mut self,
        id_or_name: &str,
        patch: ServicePatch,
    ) -> Result<ManagedService, ServiceError> {
        let index = self.managed_index(id_or_name)?;
        let id = self.file.services[index].id.clone();
        let name = patch.name.as_deref().map(check_name).transpose()?;
        let target = patch.target.as_deref().map(check_target).transpose()?;
        let kind = patch.kind.as_deref().map(check_kind).transpose()?;
        if let Some(name) = &name
            && self.name_in_use(name, Some(&id))
        {
            return Err(ServiceError::NameTaken(name.clone()));
        }
        let service = &mut self.file.services[index];
        if let Some(name) = name {
            service.name = name;
        }
        if let Some(target) = target {
            service.target = target;
        }
        if let Some(kind) = kind {
            service.kind = kind;
        }
        Ok(service.clone())
    }

    /// Removes a managed service and remembers its id.
    pub fn remove(&mut self, id_or_name: &str) -> Result<ManagedService, ServiceError> {
        let index = self.managed_index(id_or_name)?;
        let service = self.file.services.remove(index);
        self.file
            .retired_ids
            .retain(|retired| *retired != service.id);
        self.file.retired_ids.push(service.id.clone());
        let excess = self.file.retired_ids.len().saturating_sub(MAX_RETIRED_IDS);
        self.file.retired_ids.drain(..excess);
        Ok(service)
    }
}

/// The two files a node takes its services from.
#[derive(Debug, Clone)]
pub struct ServiceSource {
    /// node.toml; `None` when the configuration came from the environment.
    pub config_path: Option<PathBuf>,
    /// `services.json`.
    pub file_path: PathBuf,
}

/// When and how big each file was, to notice a change.
pub type Stamp = [Option<(SystemTime, u64)>; 2];

fn stamp_of(path: Option<&Path>) -> Option<(SystemTime, u64)> {
    let meta = std::fs::metadata(path?).ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

impl ServiceSource {
    pub fn new(config_path: Option<PathBuf>, data_dir: &Path) -> Self {
        Self {
            config_path,
            file_path: services_path(data_dir),
        }
    }

    pub fn stamp(&self) -> Stamp {
        [
            stamp_of(self.config_path.as_deref()),
            stamp_of(Some(&self.file_path)),
        ]
    }

    /// node.toml's services as they are now (the rest of node.toml applies
    /// at the next start).
    pub fn config_services(
        &self,
        fallback: &[ServiceConfig],
    ) -> anyhow::Result<Vec<ServiceConfig>> {
        Ok(match &self.config_path {
            Some(path) => NodeConfig::load(path)?.services,
            None => fallback.to_vec(),
        })
    }

    /// node.toml's services merged with `services.json`.
    pub fn load(&self, fallback_config: &[ServiceConfig]) -> anyhow::Result<Registry> {
        let config = self.config_services(fallback_config)?;
        Ok(Registry::new(config, ServicesFile::load(&self.file_path)?))
    }
}

/// Gives a file written in the data directory to the directory's owner.
/// Run as root (`sudo paln` on a NAS, whose node runs as the package's own
/// user), a file would otherwise end up owned by root and the node could
/// not read it.
pub fn give_to_owner(path: &Path, data_dir: &Path) {
    #[cfg(not(unix))]
    let _ = (path, data_dir);
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        if let (Ok(dir), Ok(file)) = (std::fs::metadata(data_dir), std::fs::metadata(path))
            && (dir.uid(), dir.gid()) != (file.uid(), file.gid())
        {
            let _ = std::os::unix::fs::lchown(path, Some(dir.uid()), Some(dir.gid()));
        }
    }
}

pub fn services_path(data_dir: &Path) -> PathBuf {
    data_dir.join("services.json")
}

/// Changes `services.json` under a file lock, so the node, the command line
/// and the web page cannot overwrite each other's changes. `change` sees
/// the merged list (node.toml as given); the file is written only when it
/// succeeds.
pub fn modify<T>(
    data_dir: &Path,
    config: &[ServiceConfig],
    change: impl FnOnce(&mut Registry) -> Result<T, ServiceError>,
) -> anyhow::Result<Result<(T, Registry), ServiceError>> {
    std::fs::create_dir_all(data_dir)
        .with_context(|| format!("cannot create {}", data_dir.display()))?;
    let lock_path = data_dir.join("services.lock");
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&lock_path)
        .with_context(|| format!("cannot open {}", lock_path.display()))?;
    File::lock(&lock).with_context(|| format!("cannot lock {}", lock_path.display()))?;
    let path = services_path(data_dir);
    let mut registry = Registry::new(config.to_vec(), ServicesFile::load(&path)?);
    let value = match change(&mut registry) {
        Ok(value) => value,
        Err(error) => return Ok(Err(error)),
    };
    registry.file.revision += 1;
    registry.file.version = file_version();
    registry.file.save(&path)?;
    give_to_owner(&path, data_dir);
    give_to_owner(&lock_path, data_dir);
    drop(lock);
    Ok(Ok((value, registry)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(id: &str, name: Option<&str>) -> ServiceConfig {
        ServiceConfig {
            id: id.into(),
            name: name.map(Into::into),
            kind: "http".into(),
            target: "127.0.0.1:8096".into(),
        }
    }

    fn new(name: &str, target: &str) -> NewService {
        NewService {
            name: name.into(),
            target: target.into(),
            ..NewService::default()
        }
    }

    #[test]
    fn ids_come_from_the_name_or_else_the_kind() {
        let none = |_: &str| false;
        assert_eq!(generate_id("Navidrome", "http", none), "navidrome");
        assert_eq!(generate_id("  My  Music!! ", "http", none), "my-music");
        assert_eq!(generate_id("家里的音乐", "subsonic", none), "subsonic");
        assert_eq!(generate_id("家里 NAS 的 SMB", "smb", none), "nas-smb");
        assert_eq!(generate_id("照片", "", none), "svc");
        assert_eq!(
            generate_id(&"x".repeat(100), "tcp", none),
            "x".repeat(ID_STEM)
        );
        let taken = |id: &str| ["smb", "smb-2"].contains(&id);
        assert_eq!(generate_id("共享", "smb", taken), "smb-3");
        assert!(is_valid_service_id(&generate_id("-_-", "-", none)));
    }

    #[test]
    fn names_are_unique_and_checked() {
        let mut registry = Registry::new(vec![config("jellyfin", None)], ServicesFile::default());
        let music = registry
            .add(new("家里的音乐", "127.0.0.1:4533"), 7)
            .unwrap();
        assert_eq!(
            (music.id.as_str(), music.kind.as_str(), music.added_at),
            ("subsonic", "subsonic", 7)
        );
        assert_eq!(
            registry.add(new(" 家里的音乐 ", "127.0.0.1:1"), 0),
            Err(ServiceError::NameTaken("家里的音乐".into()))
        );
        // node.toml's names count, a missing name being the id.
        assert_eq!(
            registry
                .add(new("JellyFin", "127.0.0.1:1"), 0)
                .unwrap_err()
                .code(),
            "name_taken"
        );
        for bad in ["", "   ", "a\u{7}b"] {
            assert_eq!(
                registry.add(new(bad, "h:1"), 0).unwrap_err().code(),
                "invalid"
            );
        }
        assert_eq!(
            registry
                .add(new(&"名".repeat(65), "h:1"), 0)
                .unwrap_err()
                .code(),
            "invalid"
        );
        for bad in ["h", "h:0", ":80", "h:99999", "a b:1", "http://h:1"] {
            assert_eq!(
                registry.add(new("x", bad), 0).unwrap_err().code(),
                "invalid",
                "{bad}"
            );
        }
        let mut odd = new("odd", "h:1");
        odd.kind = Some("Web DAV".into());
        assert_eq!(registry.add(odd, 0).unwrap_err().code(), "invalid");
        let mut chosen = new("chosen", "[fd00::1]:445");
        chosen.id = Some("jellyfin".into());
        assert_eq!(
            registry.add(chosen.clone(), 0),
            Err(ServiceError::IdTaken("jellyfin".into()))
        );
        chosen.id = Some("my-share".into());
        assert_eq!(registry.add(chosen, 0).unwrap().kind, "smb");
    }

    #[test]
    fn renaming_keeps_the_id_and_node_toml_stays_read_only() {
        let mut registry = Registry::new(
            vec![config("jellyfin", Some("Jellyfin"))],
            ServicesFile::default(),
        );
        registry.add(new("Music", "127.0.0.1:4533"), 0).unwrap();
        let renamed = registry
            .update(
                "music",
                ServicePatch {
                    name: Some("家里的音乐".into()),
                    ..ServicePatch::default()
                },
            )
            .unwrap();
        assert_eq!(
            (renamed.id.as_str(), renamed.name.as_str()),
            ("music", "家里的音乐")
        );
        // By name too, and to its own name in another case.
        registry
            .update(
                "家里的音乐",
                ServicePatch {
                    target: Some("192.168.1.10:4533".into()),
                    kind: Some("http".into()),
                    name: Some("家里的音乐".into()),
                },
            )
            .unwrap();
        assert_eq!(registry.file.services[0].target, "192.168.1.10:4533");
        assert_eq!(
            registry.update("Jellyfin", ServicePatch::default()),
            Err(ServiceError::InNodeToml("Jellyfin".into()))
        );
        assert_eq!(
            registry.remove("jellyfin").unwrap_err().code(),
            "in_node_toml"
        );
        assert_eq!(
            registry.remove("nothing").unwrap_err(),
            ServiceError::NotFound("nothing".into())
        );
        assert_eq!(
            registry
                .update(
                    "music",
                    ServicePatch {
                        name: Some("jellyfin".into()),
                        ..ServicePatch::default()
                    }
                )
                .unwrap_err()
                .code(),
            "name_taken"
        );
    }

    #[test]
    fn removed_ids_are_not_handed_out_again() {
        let mut registry = Registry::new(Vec::new(), ServicesFile::default());
        registry.add(new("Photos", "127.0.0.1:2342"), 0).unwrap();
        registry.remove("photos").unwrap();
        assert_eq!(registry.file.retired_ids, ["photos"]);
        let again = registry.add(new("Photos", "127.0.0.1:2342"), 0).unwrap();
        assert_eq!(again.id, "photos-2");
        // Asked for by name, an old id is fine.
        let mut chosen = new("Old photos", "127.0.0.1:2343");
        chosen.id = Some("photos".into());
        assert_eq!(registry.add(chosen, 0).unwrap().id, "photos");
        assert!(registry.file.retired_ids.is_empty());
        for n in 0..(MAX_RETIRED_IDS + 5) {
            let added = registry.add(new(&format!("s{n}"), "h:1"), 0).unwrap();
            registry.remove(&added.id).unwrap();
        }
        assert_eq!(registry.file.retired_ids.len(), MAX_RETIRED_IDS);
        assert_eq!(registry.file.retired_ids[0], "s5");
    }

    #[test]
    fn node_toml_shadows_managed_services_with_its_ids_and_names() {
        let file = ServicesFile {
            services: vec![
                ManagedService {
                    id: "navidrome".into(),
                    name: "Other".into(),
                    kind: "http".into(),
                    target: "h:1".into(),
                    added_at: 0,
                },
                ManagedService {
                    id: "music".into(),
                    name: "navidrome".into(),
                    kind: "http".into(),
                    target: "h:2".into(),
                    added_at: 0,
                },
                ManagedService {
                    id: "smb".into(),
                    name: "Files".into(),
                    kind: "smb".into(),
                    target: "h:445".into(),
                    added_at: 0,
                },
            ],
            ..ServicesFile::default()
        };
        let registry = Registry::new(vec![config("navidrome", None)], file);
        let shadowed: Vec<(String, bool)> = registry
            .list()
            .into_iter()
            .map(|listed| (listed.id, listed.shadowed))
            .collect();
        assert_eq!(
            shadowed,
            [
                ("navidrome".to_owned(), false),
                ("navidrome".to_owned(), true),
                ("music".to_owned(), true),
                ("smb".to_owned(), false),
            ]
        );
        let ids: Vec<String> = registry.effective().into_iter().map(|s| s.id).collect();
        assert_eq!(ids, ["navidrome", "smb"]);
        assert_eq!(registry.find("navidrome").unwrap().source, Source::Config);
    }

    #[test]
    fn changes_are_saved_under_a_lock_and_noticed() {
        let dir = tempfile::tempdir().unwrap();
        let source = ServiceSource::new(None, dir.path());
        let before = source.stamp();
        let ((), registry) = modify(dir.path(), &[], |registry| {
            registry
                .add(new("家里的音乐", "127.0.0.1:4533"), 1)
                .map(drop)
        })
        .unwrap()
        .unwrap();
        assert_eq!(registry.file.revision, 1);
        assert_ne!(source.stamp(), before);
        let loaded = source.load(&[]).unwrap();
        assert_eq!(loaded.effective()[0].name.as_deref(), Some("家里的音乐"));
        // A refused change writes nothing.
        let stamp = source.stamp();
        let refused = modify(dir.path(), &[], |registry| registry.remove("nothing")).unwrap();
        assert!(refused.is_err());
        assert_eq!(source.stamp(), stamp);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(services_path(dir.path()))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }
    }
}
