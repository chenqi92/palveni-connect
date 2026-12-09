//! Where `paln` gets its data: the running node over its control socket,
//! or, when the node is not running, the files in its data directory. A
//! demo backend serves the tests and the README pictures.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use hyper::Method;
use palveni_connect_proto::SecretIdentity;
use palveni_connect_proto::time::unix_now;
use serde::Serialize;
use tokio::runtime::Handle;

use crate::config::NodeConfig;
use crate::enroll::{self, SavedNode};
use crate::host::{AccountView, HostStatus, LockView, RelayView, ShownCode, WebView};
use crate::local::{LocalClient, LocalError};
use crate::lock::LockState;
use crate::logs::LogLine;
use crate::node::{NetworkSummary, RelayLatency};
use crate::probe::Found;
use crate::services::{self, ListedService, NewService, ServicePatch, ServiceSource, Source};
use crate::update::{self, UpdateManager, UpdateView};

/// What one refresh shows.
#[derive(Debug, Clone)]
pub struct Snapshot {
    pub status: HostStatus,
    pub services: Vec<ListedService>,
    /// The node answers on its control socket.
    pub live: bool,
}

/// What `paln` asks of a node.
pub trait Backend {
    fn refresh(&mut self) -> Result<Snapshot, String>;
    /// Log lines after `after`.
    fn logs(&mut self, after: u64) -> Vec<LogLine>;
    fn add(&mut self, new: NewService) -> Result<String, String>;
    fn update(&mut self, id: &str, patch: ServicePatch) -> Result<String, String>;
    fn remove(&mut self, id: &str) -> Result<String, String>;
    fn probe(&mut self) -> Result<Vec<Found>, String>;
    fn start_code(&mut self) -> Result<(), String>;
    fn cancel_code(&mut self);
    fn join_with_key(&mut self, key: &str) -> Result<String, String>;
    /// Opens the web page for `secs` (0 closes it); until when.
    fn web_open(&mut self, secs: u64) -> Result<Option<u64>, String>;
    /// A one-time setup code for the web page's password.
    fn web_setup_code(&mut self) -> Result<(String, u64), String>;
    fn web_reset_password(&mut self) -> Result<(), String>;
    fn check_update(&mut self) -> Result<UpdateView, String>;
    fn apply_update(&mut self) -> Result<UpdateView, String>;
}

fn segment(text: &str) -> String {
    text.bytes()
        .map(|byte| {
            if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
                char::from(byte).to_string()
            } else {
                format!("%{byte:02X}")
            }
        })
        .collect()
}

/// The real node: its control socket, or its files while it is stopped.
pub struct LiveBackend {
    rt: Handle,
    client: LocalClient,
    config_path: Option<PathBuf>,
    config: NodeConfig,
    live: bool,
    /// The code shown by a code flow this console runs itself (node stopped).
    offline_code: Arc<Mutex<Option<ShownCode>>>,
    offline_error: Arc<Mutex<Option<String>>>,
    offline_task: Option<tokio::task::JoinHandle<()>>,
    offline_updater: UpdateManager,
}

impl LiveBackend {
    pub fn new(rt: Handle, config_path: Option<PathBuf>, config: NodeConfig) -> Self {
        let offline_updater = UpdateManager::new(config.update.clone());
        Self {
            rt,
            client: LocalClient::new(&config.data_dir),
            config_path,
            config,
            live: false,
            offline_code: Arc::default(),
            offline_error: Arc::default(),
            offline_task: None,
            offline_updater,
        }
    }

    fn call<B: Serialize, T: serde::de::DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        body: Option<&B>,
    ) -> Result<T, LocalError> {
        self.rt.block_on(self.client.call(method, path, body))
    }

    fn source(&self) -> ServiceSource {
        ServiceSource::new(self.config_path.clone(), &self.config.data_dir)
    }

    /// The status a stopped node would show, from its files.
    fn offline_status(&self) -> HostStatus {
        let config = &self.config;
        let key = SecretIdentity::load(&config.key_path())
            .map(|identity| identity.public().to_string())
            .unwrap_or_default();
        let account = SavedNode::load(&config.credentials_path())
            .ok()
            .flatten()
            .map(|saved| AccountView {
                owner_name: saved.credentials.owner_name.clone(),
                control_url: saved.control_url.clone(),
                device_id: saved.credentials.device_id.clone(),
                enrolled_at: saved.enrolled_at,
                enrolled_with: saved.enrolled_with,
            });
        let lock = match LockState::load(&config.lock_path()) {
            Ok(Some(state)) => LockView {
                locked: state.is_locked(),
                keys: state
                    .keys
                    .iter()
                    .map(palveni_connect_proto::lock::fingerprint)
                    .collect(),
                generation: state.generation,
                first_lock_until: state.first_lock_open(unix_now()),
            },
            _ => LockView::default(),
        };
        let services = self
            .source()
            .load(&config.services)
            .map(|registry| registry.effective().len())
            .unwrap_or(0);
        HostStatus {
            version: env!("CARGO_PKG_VERSION").to_owned(),
            node_key: key,
            name: config.display_name(),
            control_url: config.control_url.clone(),
            data_dir: config.data_dir.display().to_string(),
            account,
            enrolling: self
                .offline_code
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone(),
            enroll_error: self
                .offline_error
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone(),
            running: false,
            online: false,
            suspended: false,
            last_sync_at: None,
            home_relay: None,
            relays: Vec::new(),
            tunnels: 0,
            network: NetworkSummary::default(),
            lock,
            services,
            web: WebView {
                enabled: config.web.enabled,
                open_until: crate::web::WebState::load(&config.data_dir).open_now(unix_now()),
                listening: Vec::new(),
                password_set: crate::web::AuthFile::load(&config.data_dir)
                    .map(|auth| auth.password_hash.is_some())
                    .unwrap_or(false),
                gateway: false,
            },
            update: self.offline_updater.view(),
            now: unix_now(),
        }
    }

    fn modify(
        &self,
        change: impl FnOnce(
            &mut services::Registry,
        ) -> Result<services::ManagedService, services::ServiceError>,
    ) -> Result<services::ManagedService, String> {
        let config_services = self
            .source()
            .config_services(&self.config.services)
            .map_err(|error| format!("{error:#}"))?;
        match services::modify(&self.config.data_dir, &config_services, change) {
            Ok(Ok((service, _))) => Ok(service),
            Ok(Err(error)) => Err(error.to_string()),
            Err(error) => Err(format!("{error:#}")),
        }
    }
}

/// After joining from the console as root (the node stopped), the node's
/// key and credentials must stay readable by the node's own user.
fn give_files_to_owner(config: &NodeConfig) {
    for path in [config.key_path(), config.credentials_path()] {
        services::give_to_owner(&path, &config.data_dir);
    }
}

fn message(error: LocalError) -> String {
    error.to_string()
}

impl Backend for LiveBackend {
    fn refresh(&mut self) -> Result<Snapshot, String> {
        match self.call::<(), HostStatus>(Method::GET, "/v1/status", None) {
            Ok(mut status) => {
                self.live = true;
                if !status.update.can_self_update && update::can_replace_current_exe() {
                    status.update.can_self_update = true;
                    status.update.manual_command = None;
                }
                let services = self
                    .call::<(), Vec<ListedService>>(Method::GET, "/v1/services", None)
                    .map_err(message)?;
                Ok(Snapshot {
                    status,
                    services,
                    live: true,
                })
            }
            Err(LocalError::NotRunning(_)) => {
                self.live = false;
                let services = self
                    .source()
                    .load(&self.config.services)
                    .map(|registry| registry.list())
                    .map_err(|error| format!("{error:#}"))?;
                Ok(Snapshot {
                    status: self.offline_status(),
                    services,
                    live: false,
                })
            }
            Err(error) => Err(message(error)),
        }
    }

    fn logs(&mut self, after: u64) -> Vec<LogLine> {
        if !self.live {
            return Vec::new();
        }
        self.call::<(), Vec<LogLine>>(Method::GET, &format!("/v1/logs?after={after}"), None)
            .unwrap_or_default()
    }

    fn add(&mut self, new: NewService) -> Result<String, String> {
        if self.live {
            let added: services::ManagedService = self
                .call(Method::POST, "/v1/services", Some(&new))
                .map_err(message)?;
            return Ok(added.id);
        }
        self.modify(|registry| registry.add(new, unix_now()))
            .map(|added| added.id)
    }

    fn update(&mut self, id: &str, patch: ServicePatch) -> Result<String, String> {
        if self.live {
            let changed: services::ManagedService = self
                .call(
                    Method::PATCH,
                    &format!("/v1/services/{}", segment(id)),
                    Some(&patch),
                )
                .map_err(message)?;
            return Ok(changed.id);
        }
        self.modify(|registry| registry.update(id, patch))
            .map(|changed| changed.id)
    }

    fn remove(&mut self, id: &str) -> Result<String, String> {
        if self.live {
            let removed: services::ManagedService = self
                .call::<(), _>(
                    Method::DELETE,
                    &format!("/v1/services/{}", segment(id)),
                    None,
                )
                .map_err(message)?;
            return Ok(removed.id);
        }
        self.modify(|registry| registry.remove(id))
            .map(|removed| removed.id)
    }

    fn probe(&mut self) -> Result<Vec<Found>, String> {
        if self.live {
            return self
                .call::<(), Vec<Found>>(Method::POST, "/v1/services/probe", None)
                .map_err(message);
        }
        let mut found = self.rt.block_on(crate::probe::probe());
        let known: Vec<String> = self
            .source()
            .load(&self.config.services)
            .map(|registry| {
                registry
                    .list()
                    .into_iter()
                    .map(|listed| listed.target)
                    .collect()
            })
            .unwrap_or_default();
        found.retain(|service| !known.contains(&service.target));
        Ok(found)
    }

    fn start_code(&mut self) -> Result<(), String> {
        if self.live {
            return self
                .call::<_, serde_json::Value>(
                    Method::POST,
                    "/v1/enroll",
                    Some(&serde_json::json!({})),
                )
                .map(drop)
                .map_err(message);
        }
        if self
            .offline_task
            .as_ref()
            .is_some_and(|task| !task.is_finished())
        {
            return Ok(());
        }
        let identity = SecretIdentity::load_or_create(&self.config.key_path())
            .map_err(|error| error.to_string())?;
        let config = self.config.clone();
        let code = self.offline_code.clone();
        let failed = self.offline_error.clone();
        *failed.lock().unwrap_or_else(PoisonError::into_inner) = None;
        self.offline_task = Some(self.rt.spawn(async move {
            let shown = code.clone();
            let result = enroll::join(&config, &identity, None, move |started| {
                *shown.lock().unwrap_or_else(PoisonError::into_inner) =
                    Some(ShownCode::from_started(started));
            })
            .await;
            *code.lock().unwrap_or_else(PoisonError::into_inner) = None;
            give_files_to_owner(&config);
            if let Err(error) = result {
                *failed.lock().unwrap_or_else(PoisonError::into_inner) = Some(format!("{error:#}"));
            }
        }));
        Ok(())
    }

    fn cancel_code(&mut self) {
        if self.live {
            let _ = self.call::<(), serde_json::Value>(Method::DELETE, "/v1/enroll", None);
        }
        if let Some(task) = self.offline_task.take() {
            task.abort();
        }
        *self
            .offline_code
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = None;
    }

    fn join_with_key(&mut self, key: &str) -> Result<String, String> {
        if self.live {
            let reply: crate::api::EnrollReply = self
                .call(
                    Method::POST,
                    "/v1/enroll",
                    Some(&serde_json::json!({ "key": key })),
                )
                .map_err(message)?;
            return Ok(reply
                .account
                .map(|account| account.owner_name)
                .unwrap_or_default());
        }
        let identity = SecretIdentity::load_or_create(&self.config.key_path())
            .map_err(|error| error.to_string())?;
        let joined = self
            .rt
            .block_on(enroll::join(&self.config, &identity, Some(key), |_| {}))
            .map(|saved| saved.credentials.owner_name)
            .map_err(|error| format!("{error:#}"));
        give_files_to_owner(&self.config);
        joined
    }

    fn web_open(&mut self, secs: u64) -> Result<Option<u64>, String> {
        if self.live {
            let opened: crate::api::WebOpened = self
                .call(
                    Method::POST,
                    "/v1/web",
                    Some(&serde_json::json!({ "openSecs": secs })),
                )
                .map_err(message)?;
            return Ok(opened.open_until);
        }
        crate::web::open_for(&self.config.data_dir, secs).map_err(|error| format!("{error:#}"))
    }

    fn web_setup_code(&mut self) -> Result<(String, u64), String> {
        if self.live {
            let code: crate::api::SetupCode = self
                .call::<(), _>(Method::POST, "/v1/web/setup-code", None)
                .map_err(message)?;
            return Ok((code.code, code.expires_at));
        }
        crate::web::issue_setup_code(&self.config.data_dir).map_err(|error| format!("{error:#}"))
    }

    fn web_reset_password(&mut self) -> Result<(), String> {
        if self.live {
            return self
                .call::<(), serde_json::Value>(Method::POST, "/v1/web/reset-password", None)
                .map(drop)
                .map_err(message);
        }
        crate::web::reset_password(&self.config.data_dir).map_err(|error| format!("{error:#}"))
    }

    fn check_update(&mut self) -> Result<UpdateView, String> {
        if self.live {
            let mut view: UpdateView = self
                .call::<(), _>(Method::POST, "/v1/update/check", None)
                .map_err(message)?;
            if !view.can_self_update && update::can_replace_current_exe() {
                view.can_self_update = true;
                view.manual_command = None;
            }
            return Ok(view);
        }
        self.rt.block_on(self.offline_updater.check())
    }

    fn apply_update(&mut self) -> Result<UpdateView, String> {
        if self.live {
            let daemon_view: Option<UpdateView> =
                self.call::<(), _>(Method::GET, "/v1/update", None).ok();
            if daemon_view.as_ref().is_some_and(|v| v.can_self_update) {
                return self
                    .call(
                        Method::POST,
                        "/v1/update/apply",
                        Some(&serde_json::json!({ "restart": true })),
                    )
                    .map_err(message);
            }
        }
        // Perform privileged replacement directly from `paln` (e.g. `sudo paln`
        // when the systemd daemon itself runs under `ProtectSystem=strict`),
        // then restart the active service if one is running.
        let applied = self.rt.block_on(self.offline_updater.apply())?;
        if applied.pending_restart_version.is_some() {
            let data_dir = self.config.data_dir.clone();
            let _ = self
                .rt
                .block_on(update::restart_running_service(&data_dir))
                .map_err(|err| format!("{err:#}"))?;
        }
        Ok(applied)
    }
}

/// Made-up data for the tests and the README pictures.
pub struct DemoBackend {
    pub snapshot: Snapshot,
    pub lines: Vec<LogLine>,
}

impl DemoBackend {
    /// A node that has joined, with relays, tunnels and services.
    pub fn joined() -> Self {
        let now = unix_now();
        let relays = [
            ("https://relay-east.example.net:3341/", Some(18), true),
            ("https://relay-west.example.net:3341/", Some(146), false),
            ("https://relay-data.example.net:3351/", Some(21), false),
        ];
        let status = HostStatus {
            version: env!("CARGO_PKG_VERSION").to_owned(),
            node_key: "5f0c9d2a41b7e86c3d10a9f2e47b6c58d93a0e1f2b4c6d8e0a1b3c5d7e9f1a2b".into(),
            name: "home-nas".into(),
            control_url: "https://connect.example.com".into(),
            data_dir: "/var/lib/palveni-node".into(),
            account: Some(AccountView {
                owner_name: "alice".into(),
                control_url: "https://connect.example.com".into(),
                device_id: "dev_01".into(),
                enrolled_at: Some(now - 9 * 86_400),
                enrolled_with: Some(enroll::EnrollMethod::Code),
            }),
            enrolling: None,
            enroll_error: None,
            running: true,
            online: true,
            suspended: false,
            last_sync_at: Some(now - 6),
            home_relay: Some(relays[0].0.into()),
            relays: relays
                .iter()
                .map(|(url, rtt, home)| RelayView {
                    url: (*url).into(),
                    rtt_ms: *rtt,
                    home: *home,
                })
                .collect(),
            tunnels: 3,
            network: NetworkSummary {
                relays: relays
                    .iter()
                    .filter_map(|(url, rtt, _)| {
                        rtt.map(|rtt_ms| RelayLatency {
                            url: (*url).into(),
                            rtt_ms,
                        })
                    })
                    .collect(),
                udp_v4: true,
                udp_v6: true,
                mapping_varies: Some(false),
                measured_at: Some(now - 20),
            },
            lock: LockView {
                locked: true,
                keys: vec!["7aa9-5f00-ab30-7937".into()],
                generation: 2,
                first_lock_until: None,
            },
            services: 4,
            web: WebView {
                enabled: false,
                open_until: None,
                listening: Vec::new(),
                password_set: true,
                gateway: false,
            },
            update: UpdateView::default(),
            now,
        };
        let service =
            |id: &str, name: &str, kind: &str, target: &str, source: Source| ListedService {
                id: id.into(),
                name: name.into(),
                kind: kind.into(),
                target: target.into(),
                source,
                shadowed: false,
            };
        let services = vec![
            service(
                "navidrome",
                "Navidrome",
                "subsonic",
                "127.0.0.1:4533",
                Source::Config,
            ),
            service(
                "subsonic",
                "家里的音乐",
                "subsonic",
                "192.168.1.10:4533",
                Source::Managed,
            ),
            service(
                "smb",
                "照片和文档",
                "smb",
                "192.168.1.10:445",
                Source::Managed,
            ),
            service(
                "jellyfin",
                "Jellyfin",
                "http",
                "127.0.0.1:8096",
                Source::Managed,
            ),
        ];
        let lines = [
            "INFO palveni_node: node lock on: only devices certified by the owner's lock keys get in keys=1",
            "INFO palveni_connect_node::node: node listening node=5f0c9d2a… owner=alice relays=3",
            "INFO palveni_connect_node::node: relay added url=https://relay-data.example.net:3351/",
            "INFO palveni_connect_node::node: tunnel open client=8be1… user=alice relay=false services=[\"*\"]",
            "INFO palveni_connect_node::node: services changed services=4",
            "WARN palveni_connect_node::node: service unreachable service=jellyfin error=Connection refused",
            "INFO palveni_connect_node::node: tunnel open client=41d7… user=bob relay=false services=[\"subsonic\"]",
        ]
        .iter()
        .enumerate()
        .map(|(n, line)| LogLine {
            seq: n as u64 + 1,
            line: format!("2026-12-05T08:{:02}:{:02}Z  {line}", 10 + n, (n * 7) % 60),
        })
        .collect();
        Self {
            snapshot: Snapshot {
                status,
                services,
                live: true,
            },
            lines,
        }
    }

    /// A node waiting to be added, showing its code.
    pub fn waiting() -> Self {
        let mut demo = Self::joined();
        let status = &mut demo.snapshot.status;
        status.account = None;
        status.running = false;
        status.online = false;
        status.tunnels = 0;
        status.relays.clear();
        status.home_relay = None;
        status.last_sync_at = None;
        status.lock = LockView::default();
        status.enrolling = Some(ShownCode {
            short: Some("KX7M-4QPD".into()),
            full: "KX7M-4QPD-9WTH-C3NB".into(),
            expires_at: status.now + 540,
        });
        demo
    }
}

impl Backend for DemoBackend {
    fn refresh(&mut self) -> Result<Snapshot, String> {
        Ok(self.snapshot.clone())
    }

    fn logs(&mut self, after: u64) -> Vec<LogLine> {
        self.lines
            .iter()
            .filter(|line| line.seq > after)
            .cloned()
            .collect()
    }

    fn add(&mut self, new: NewService) -> Result<String, String> {
        let config: Vec<_> = Vec::new();
        let mut registry = services::Registry::new(config, services::ServicesFile::default());
        for listed in &self.snapshot.services {
            registry.file.services.push(services::ManagedService {
                id: listed.id.clone(),
                name: listed.name.clone(),
                kind: listed.kind.clone(),
                target: listed.target.clone(),
                added_at: 0,
            });
        }
        let added = registry.add(new, 0).map_err(|error| error.to_string())?;
        self.snapshot.services.push(ListedService {
            id: added.id.clone(),
            name: added.name,
            kind: added.kind,
            target: added.target,
            source: Source::Managed,
            shadowed: false,
        });
        Ok(added.id)
    }

    fn update(&mut self, id: &str, patch: ServicePatch) -> Result<String, String> {
        let service = self
            .snapshot
            .services
            .iter_mut()
            .find(|listed| listed.id == id)
            .ok_or_else(|| format!("no service is called `{id}`"))?;
        if service.source == Source::Config {
            return Err(services::ServiceError::InNodeToml(service.name.clone()).to_string());
        }
        if let Some(name) = patch.name {
            service.name = services::check_name(&name).map_err(|e| e.to_string())?;
        }
        if let Some(target) = patch.target {
            service.target = services::check_target(&target).map_err(|e| e.to_string())?;
        }
        if let Some(kind) = patch.kind {
            service.kind = services::check_kind(&kind).map_err(|e| e.to_string())?;
        }
        Ok(id.to_owned())
    }

    fn remove(&mut self, id: &str) -> Result<String, String> {
        let index = self
            .snapshot
            .services
            .iter()
            .position(|listed| listed.id == id)
            .ok_or_else(|| format!("no service is called `{id}`"))?;
        if self.snapshot.services[index].source == Source::Config {
            return Err(services::ServiceError::InNodeToml(
                self.snapshot.services[index].name.clone(),
            )
            .to_string());
        }
        self.snapshot.services.remove(index);
        Ok(id.to_owned())
    }

    fn probe(&mut self) -> Result<Vec<Found>, String> {
        Ok(vec![
            Found {
                name: "Plex".into(),
                kind: "http".into(),
                target: "127.0.0.1:32400".into(),
            },
            Found {
                name: "Audiobookshelf".into(),
                kind: "http".into(),
                target: "127.0.0.1:13378".into(),
            },
        ])
    }

    fn start_code(&mut self) -> Result<(), String> {
        self.snapshot.status.enrolling = DemoBackend::waiting().snapshot.status.enrolling;
        Ok(())
    }

    fn cancel_code(&mut self) {
        self.snapshot.status.enrolling = None;
    }

    fn join_with_key(&mut self, key: &str) -> Result<String, String> {
        if key.starts_with("pck_") {
            Ok("alice".into())
        } else {
            Err("the control server answered 404 (not_found): unknown key".into())
        }
    }

    fn web_open(&mut self, secs: u64) -> Result<Option<u64>, String> {
        let web = &mut self.snapshot.status.web;
        web.open_until = (secs > 0).then(|| unix_now() + secs);
        web.listening = if secs > 0 {
            vec!["127.0.0.1:7272".into()]
        } else {
            Vec::new()
        };
        Ok(web.open_until)
    }

    fn web_setup_code(&mut self) -> Result<(String, u64), String> {
        Ok(("7KQM-X2PD-HT".into(), unix_now() + 86_400))
    }

    fn web_reset_password(&mut self) -> Result<(), String> {
        self.snapshot.status.web.password_set = false;
        Ok(())
    }

    fn check_update(&mut self) -> Result<UpdateView, String> {
        let upd = &mut self.snapshot.status.update;
        upd.last_checked_at = Some(unix_now());
        if upd.latest_version.is_none() {
            upd.latest_version = Some("9.9.9".into());
            upd.update_available = true;
            upd.can_self_update = true;
            upd.asset_name = Some("palveni-node-9.9.9-linux-x86_64.tar.gz".into());
        }
        Ok(upd.clone())
    }

    fn apply_update(&mut self) -> Result<UpdateView, String> {
        let upd = &mut self.snapshot.status.update;
        let target = upd
            .latest_version
            .clone()
            .unwrap_or_else(|| "9.9.9".to_owned());
        upd.pending_restart_version = Some(target.clone());
        upd.update_available = false;
        self.snapshot.status.version = target;
        Ok(upd.clone())
    }
}
