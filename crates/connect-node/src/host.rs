//! `palveni-node run`: the node, and what manages it on this machine.
//!
//! The host keeps running before the node has joined an account, so `paln`
//! and the web page can show the code to enter in the app; once it joins,
//! the node starts in place. Services changed through the interfaces apply
//! at once; services changed in the files (node.toml, services.json) within
//! a few seconds.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use palveni_connect_proto::api::EnrollStarted;
use palveni_connect_proto::enroll_code::EnrollCode;
use palveni_connect_proto::lock::{check_key_count, fingerprint, normalize_keys, parse_keys};
use palveni_connect_proto::time::unix_now;
use palveni_connect_proto::{EndpointKey, SecretIdentity};
use serde::{Deserialize, Serialize};
use tokio::sync::Notify;
use tokio::task::AbortHandle;
use tokio_util::sync::CancellationToken;
use tracing::{error, info, warn};

use crate::config::{NodeConfig, ServiceConfig};
use crate::enroll::{self, EnrollMethod, SavedNode};
use crate::lock::LockState;
use crate::logs::LogTail;
use crate::netinfo;
use crate::node::{NetworkSummary, Node, NodeOptions};
use crate::services::{
    self, ListedService, ManagedService, NewService, ServiceError, ServicePatch, ServiceSource,
    Stamp,
};
use crate::update::{UpdateManager, UpdateView};

/// How often a running node looks for changed service files.
pub const SERVICE_CHECK_EVERY: Duration = Duration::from_secs(2);
/// How often a node that has not joined says so in its log.
const WAITING_REMINDER: Duration = Duration::from_secs(600);
/// A one-time enrollment key left by an installer (NAS packages).
pub const ENROLL_KEY_FILE: &str = "enroll.key";
/// Lock keys left by an installer, taken at the first start.
pub const LOCK_KEYS_FILE: &str = "lock-keys";

pub struct HostConfig {
    /// node.toml, or `None` when the configuration came from the environment.
    pub config_path: Option<PathBuf>,
    pub config: NodeConfig,
    pub identity: SecretIdentity,
    /// `PALVENI_NODE_LOCK_KEYS`: taken when the node has no lock state yet.
    pub lock_keys: Vec<EndpointKey>,
    /// `PALVENI_NODE_ENROLL_KEY`.
    pub enroll_key: Option<String>,
    /// Timings and limits; the lock settings come from `config`.
    pub options: NodeOptions,
    pub logs: LogTail,
}

/// The code a node shows while it waits to be added to an account.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShownCode {
    /// The first 8 symbols, enough on this node's own network; `None` from
    /// older control servers, whose codes are 8 symbols long.
    pub short: Option<String>,
    pub full: String,
    pub expires_at: u64,
}

impl ShownCode {
    pub fn from_started(started: &EnrollStarted) -> Self {
        match EnrollCode::parse(&started.user_code) {
            Some(code) if code.is_full() => Self {
                short: Some(code.short().to_owned()),
                full: code.as_str().to_owned(),
                expires_at: started.expires_at,
            },
            _ => Self {
                short: None,
                full: started.user_code.clone(),
                expires_at: started.expires_at,
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountView {
    pub owner_name: String,
    pub control_url: String,
    pub device_id: String,
    pub enrolled_at: Option<u64>,
    pub enrolled_with: Option<EnrollMethod>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RelayView {
    pub url: String,
    pub rtt_ms: Option<u32>,
    pub home: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LockView {
    pub locked: bool,
    /// Fingerprints of the lock keys.
    pub keys: Vec<String>,
    pub generation: u64,
    /// While unlocked: until when the owner's app may set the first lock.
    pub first_lock_until: Option<u64>,
}

/// The web page, as the host reports it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebView {
    /// `[web] enabled` in the configuration.
    pub enabled: bool,
    /// Opened for a while (`palveni-node web open`): until this time.
    pub open_until: Option<u64>,
    /// Where it listens now (empty while closed).
    pub listening: Vec<String>,
    pub password_set: bool,
    /// Served through the NAS system's own gateway.
    pub gateway: bool,
}

/// Everything `paln` and the web page show.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostStatus {
    pub version: String,
    pub node_key: String,
    pub name: String,
    pub control_url: String,
    pub data_dir: String,
    pub account: Option<AccountView>,
    pub enrolling: Option<ShownCode>,
    pub enroll_error: Option<String>,
    /// The node is running (it has joined an account).
    pub running: bool,
    /// Synced, accepted by the control server and reachable through a relay.
    pub online: bool,
    pub suspended: bool,
    pub last_sync_at: Option<u64>,
    pub home_relay: Option<String>,
    pub relays: Vec<RelayView>,
    pub tunnels: usize,
    pub network: NetworkSummary,
    pub lock: LockView,
    pub services: usize,
    pub web: WebView,
    #[serde(default)]
    pub update: UpdateView,
    pub now: u64,
}

/// Why a request to the host was refused; `code()` for the interfaces.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum HostError {
    #[error(transparent)]
    Service(#[from] ServiceError),
    #[error("this node already belongs to {0}")]
    AlreadyJoined(String),
    #[error("{0}")]
    Enroll(String),
    #[error("{0}")]
    Update(String),
    #[error("{0}")]
    Internal(String),
}

impl HostError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Service(error) => error.code(),
            Self::AlreadyJoined(_) => "already_joined",
            Self::Enroll(_) => "enroll_failed",
            Self::Update(_) => "update_failed",
            Self::Internal(_) => "internal",
        }
    }
}

impl From<anyhow::Error> for HostError {
    fn from(error: anyhow::Error) -> Self {
        Self::Internal(format!("{error:#}"))
    }
}

struct Enrolling {
    code: Option<ShownCode>,
    task: AbortHandle,
}

struct Inner {
    config_path: Option<PathBuf>,
    config: NodeConfig,
    secret: [u8; 32],
    key: EndpointKey,
    lock_keys: Vec<EndpointKey>,
    env_enroll_key: Mutex<Option<String>>,
    options: NodeOptions,
    logs: LogTail,
    source: ServiceSource,
    node: Mutex<Option<Node>>,
    enrolling: Mutex<Option<Enrolling>>,
    enroll_error: Mutex<Option<String>>,
    joined: Notify,
    applied: Mutex<Stamp>,
    web: Mutex<WebView>,
    guarded_ports: Mutex<Vec<u16>>,
    update: UpdateManager,
    auto_reexec: AtomicBool,
    restart_requested: AtomicBool,
    restart_notify: Notify,
}

/// The node and its local management.
#[derive(Clone)]
pub struct NodeHost {
    inner: Arc<Inner>,
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl NodeHost {
    pub fn new(config: HostConfig) -> Self {
        let source = ServiceSource::new(config.config_path.clone(), &config.config.data_dir);
        let update = UpdateManager::new(config.config.update.clone());
        Self {
            inner: Arc::new(Inner {
                config_path: config.config_path,
                key: config.identity.public(),
                secret: config.identity.secret_bytes(),
                lock_keys: config.lock_keys,
                env_enroll_key: Mutex::new(config.enroll_key),
                options: config.options,
                logs: config.logs,
                source,
                node: Mutex::new(None),
                enrolling: Mutex::new(None),
                enroll_error: Mutex::new(None),
                joined: Notify::new(),
                applied: Mutex::new([None, None]),
                web: Mutex::new(WebView::default()),
                guarded_ports: Mutex::new(Vec::new()),
                update,
                auto_reexec: AtomicBool::new(false),
                restart_requested: AtomicBool::new(false),
                restart_notify: Notify::new(),
                config: config.config,
            }),
        }
    }

    pub fn config(&self) -> &NodeConfig {
        &self.inner.config
    }

    pub fn logs(&self) -> &LogTail {
        &self.inner.logs
    }

    fn identity(&self) -> SecretIdentity {
        SecretIdentity::from_secret_bytes(&self.inner.secret)
    }

    /// Ports of the management page on this machine. Services may not point
    /// there, and a running node refuses tunnels to them.
    pub fn guard_ports(&self, ports: Vec<u16>) {
        if let Some(node) = lock(&self.inner.node).as_ref() {
            node.guard_ports(ports.clone());
        }
        *lock(&self.inner.guarded_ports) = ports;
    }

    pub fn set_web_view(&self, view: WebView) {
        *lock(&self.inner.web) = view;
    }

    /// Notifies a running node that the host's network interfaces or power
    /// state changed, triggering an immediate relay/STUN refresh and sync.
    pub fn notify_network_changed(&self) {
        if let Some(node) = lock(&self.inner.node).as_ref() {
            node.notify_network_changed();
        }
    }

    /// Updates the local node lock keys on this device and syncs the change.
    pub fn set_lock_keys(&self, keys: Vec<EndpointKey>) -> Result<LockView, HostError> {
        let config = &self.inner.config;
        let path = config.lock_path();
        let stored = LockState::load(&path)?;
        let (mut state, _) = LockState::reconcile(stored, &config.lock.keys, &[], None)?;
        let keys = normalize_keys(keys);
        check_key_count(&keys).map_err(|error| HostError::Internal(error.to_string()))?;
        state.set_locally(keys);
        state.save(&path)?;
        if let Some(node) = lock(&self.inner.node).as_ref() {
            node.sync_now();
        }
        Ok(self.lock_view())
    }

    /// Clears the local node lock and opens the 30-minute first-lock window.
    pub fn reset_lock(&self) -> Result<LockView, HostError> {
        let config = &self.inner.config;
        let path = config.lock_path();
        let stored = LockState::load(&path)?;
        let (mut state, _) = LockState::reconcile(stored, &config.lock.keys, &[], None)?;
        state.reset(unix_now());
        state.save(&path)?;
        if let Some(node) = lock(&self.inner.node).as_ref() {
            node.sync_now();
        }
        Ok(self.lock_view())
    }

    // ------------------------------------------------------------ updates

    pub fn update_view(&self) -> UpdateView {
        self.inner.update.view()
    }

    pub fn set_auto_update(&self, auto: bool) {
        self.inner.update.set_auto_update(auto);
    }

    pub async fn check_update(&self) -> Result<UpdateView, HostError> {
        self.inner.update.check().await.map_err(HostError::Update)
    }

    pub async fn apply_update(&self) -> Result<UpdateView, HostError> {
        self.inner.update.apply().await.map_err(HostError::Update)
    }

    /// Marks this host as a standalone daemon process that should self-restart
    /// (`exec`) after an in-place update is applied.
    pub fn enable_auto_reexec(&self) {
        self.inner.auto_reexec.store(true, Ordering::SeqCst);
    }

    pub fn auto_reexec_enabled(&self) -> bool {
        self.inner.auto_reexec.load(Ordering::SeqCst)
    }

    pub fn request_restart(&self) {
        self.inner.restart_requested.store(true, Ordering::SeqCst);
        self.inner.restart_notify.notify_waiters();
    }

    pub fn take_restart_requested(&self) -> bool {
        self.inner.restart_requested.swap(false, Ordering::SeqCst)
    }

    pub fn active_tunnels(&self) -> usize {
        lock(&self.inner.node)
            .as_ref()
            .map_or(0, |node| node.status().tunnels)
    }

    fn spawn_update_loop(&self, stop: CancellationToken) -> tokio::task::JoinHandle<()> {
        let host = self.clone();
        tokio::spawn(async move {
            let initial_cfg = host.inner.update.config();
            if initial_cfg.check_hours == 0 && !initial_cfg.auto {
                return;
            }
            // Wait 30s after startup so short offline tests make no external requests.
            tokio::select! {
                () = stop.cancelled() => return,
                () = tokio::time::sleep(Duration::from_secs(30)) => {}
            }
            loop {
                let cfg = host.inner.update.config();
                if cfg.check_hours > 0 || cfg.auto {
                    match host.inner.update.check().await {
                        Ok(view)
                            if view.update_available
                                && view.auto_update
                                && view.can_self_update =>
                        {
                            info!(
                                current = %view.current_version,
                                latest = %view.latest_version.as_deref().unwrap_or(""),
                                "new release available; waiting for idle window to auto-update"
                            );
                            while host.active_tunnels() > 0 {
                                tokio::select! {
                                    () = stop.cancelled() => return,
                                    () = tokio::time::sleep(Duration::from_secs(60)) => {}
                                }
                            }
                            match host.inner.update.apply().await {
                                Ok(applied) => {
                                    if let Some(ver) = &applied.pending_restart_version {
                                        info!(version = %ver, "verified update installed");
                                        if host.auto_reexec_enabled() && host.active_tunnels() == 0
                                        {
                                            host.request_restart();
                                            return;
                                        }
                                    }
                                }
                                Err(err) => {
                                    warn!(error = %err, "automatic update failed");
                                }
                            }
                        }
                        Ok(_) => {}
                        Err(err) => {
                            warn!(error = %err, "periodic update check failed");
                        }
                    }
                }
                let hours = host.inner.update.config().check_hours.max(1);
                let wait = Duration::from_secs(hours.saturating_mul(3600));
                tokio::select! {
                    () = stop.cancelled() => return,
                    () = tokio::time::sleep(wait) => {}
                }
            }
        })
    }

    // ------------------------------------------------------------ running

    /// Runs until `shutdown`: waits to join an account if needed, then runs
    /// the node and applies service changes.
    pub async fn run(&self, shutdown: CancellationToken) -> anyhow::Result<()> {
        let update_stop = shutdown.child_token();
        let update_task = self.spawn_update_loop(update_stop.clone());
        let outcome = self.run_inner(&shutdown).await;
        update_stop.cancel();
        update_task.abort();
        outcome
    }

    async fn run_inner(&self, shutdown: &CancellationToken) -> anyhow::Result<()> {
        let Some(saved) = self.until_joined(shutdown).await? else {
            return Ok(());
        };
        let config = &self.inner.config;
        if let Some(expected) = config.server_key
            && saved.credentials.server_key != expected
        {
            anyhow::bail!(
                "this node pinned the signing key {} at enrollment, but node.toml names {expected}",
                saved.credentials.server_key
            );
        }
        if saved.control_url.trim_end_matches('/') != config.control_url.trim_end_matches('/') {
            anyhow::bail!(
                "this node enrolled with {} but the configuration names {}",
                saved.control_url,
                config.control_url
            );
        }
        let mut lock_keys = self.inner.lock_keys.clone();
        lock_keys.extend(read_lock_keys_file(&config.data_dir)?);
        let options = NodeOptions {
            port: config.port,
            bind: config.bind.clone(),
            lock: config.lock.clone(),
            initial_lock_keys: palveni_connect_proto::lock::normalize_keys(lock_keys),
            lock_file: Some(config.lock_path()),
            first_lock_until: saved.first_lock_until(),
            ..self.inner.options.clone()
        };
        let stamp = self.inner.source.stamp();
        let registry = self.inner.source.load(&config.services)?;
        for listed in registry.list().iter().filter(|listed| listed.shadowed) {
            warn!(service = %listed.id, "an added service is not applied: node.toml has its id or name");
        }
        let node = Node::start(
            self.identity(),
            &config.control_url,
            saved.credentials,
            registry.effective(),
            options,
        )?;
        node.guard_ports(lock(&self.inner.guarded_ports).clone());
        *lock(&self.inner.applied) = stamp;
        *lock(&self.inner.node) = Some(node);
        let mut ticks = tokio::time::interval(SERVICE_CHECK_EVERY);
        loop {
            if self.inner.restart_requested.load(Ordering::SeqCst) {
                break;
            }
            tokio::select! {
                () = shutdown.cancelled() => break,
                () = self.inner.restart_notify.notified() => break,
                _ = ticks.tick() => self.reload_services_if_changed(),
            }
        }
        let node = lock(&self.inner.node).take();
        if let Some(node) = node {
            node.shutdown().await;
        }
        Ok(())
    }

    /// The saved credentials, joining first with a key (environment or the
    /// installer's file) or through the interfaces. `None` on shutdown.
    async fn until_joined(
        &self,
        shutdown: &CancellationToken,
    ) -> anyhow::Result<Option<SavedNode>> {
        let config = &self.inner.config;
        let mut reminded: Option<std::time::Instant> = None;
        loop {
            if self.inner.restart_requested.load(Ordering::SeqCst) {
                return Ok(None);
            }
            if let Some(saved) = SavedNode::load(&config.credentials_path())? {
                return Ok(Some(saved));
            }
            if let Some((key, from_file)) = self.pending_key()? {
                match enroll::join(config, &self.identity(), Some(&key), |_| {}).await {
                    Ok(saved) => {
                        if from_file {
                            let _ = std::fs::remove_file(config.data_dir.join(ENROLL_KEY_FILE));
                        }
                        return Ok(Some(saved));
                    }
                    Err(error) => {
                        error!(error = %format!("{error:#}"), "cannot join with the enrollment key");
                        *lock(&self.inner.enroll_error) = Some(format!("{error:#}"));
                        if from_file {
                            let _ = std::fs::remove_file(config.data_dir.join(ENROLL_KEY_FILE));
                        }
                    }
                }
            }
            if reminded.is_none_or(|at| at.elapsed() >= WAITING_REMINDER) {
                info!(
                    "this node has not joined an account: run `paln` (or open its web page) to \
                     show its code, or set PALVENI_NODE_ENROLL_KEY to a key created in the app"
                );
                reminded = Some(std::time::Instant::now());
            }
            // `palveni-node enroll` in another process saves the credentials
            // file; look for it now and then.
            tokio::select! {
                () = shutdown.cancelled() => return Ok(None),
                () = self.inner.restart_notify.notified() => return Ok(None),
                () = self.inner.joined.notified() => {}
                () = tokio::time::sleep(Duration::from_secs(2)) => {}
            }
        }
    }

    /// A one-time key to join with: the environment's (taken once), or the
    /// file an installer left.
    fn pending_key(&self) -> anyhow::Result<Option<(String, bool)>> {
        if let Some(key) = lock(&self.inner.env_enroll_key).take() {
            return Ok(Some((key, false)));
        }
        let path = self.inner.config.data_dir.join(ENROLL_KEY_FILE);
        match std::fs::read_to_string(&path) {
            Ok(text) if !text.trim().is_empty() => Ok(Some((text.trim().to_owned(), true))),
            Ok(_) => Ok(None),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(anyhow::anyhow!("cannot read {}: {error}", path.display())),
        }
    }

    fn reload_services_if_changed(&self) {
        let stamp = self.inner.source.stamp();
        if *lock(&self.inner.applied) == stamp {
            return;
        }
        *lock(&self.inner.applied) = stamp;
        if let Err(error) = self.apply_services() {
            error!(error = %format!("{error:#}"), "the services changed but cannot be applied; keeping the current ones");
        }
    }

    fn apply_services(&self) -> anyhow::Result<()> {
        let registry = self.inner.source.load(&self.config_services())?;
        if let Some(node) = lock(&self.inner.node).as_ref() {
            node.set_services(registry.effective())?;
        }
        Ok(())
    }

    /// node.toml's services as they are now.
    fn config_services(&self) -> Vec<ServiceConfig> {
        match &self.inner.config_path {
            Some(path) => NodeConfig::load(path)
                .map(|config| config.services)
                .unwrap_or_else(|_| self.inner.config.services.clone()),
            None => self.inner.config.services.clone(),
        }
    }

    // ------------------------------------------------------------ joining

    /// Starts the code flow; the code shows in [`Self::status`].
    pub fn start_code(&self) -> Result<(), HostError> {
        let config = &self.inner.config;
        if let Some(saved) = SavedNode::load(&config.credentials_path())? {
            return Err(HostError::AlreadyJoined(saved.credentials.owner_name));
        }
        let mut enrolling = lock(&self.inner.enrolling);
        if enrolling.as_ref().is_some_and(|e| !e.task.is_finished()) {
            return Ok(());
        }
        *lock(&self.inner.enroll_error) = None;
        let host = self.clone();
        let task = tokio::spawn(async move {
            let shown = host.clone();
            let result = enroll::join(&host.inner.config, &host.identity(), None, move |started| {
                if let Some(enrolling) = lock(&shown.inner.enrolling).as_mut() {
                    enrolling.code = Some(ShownCode::from_started(started));
                }
            })
            .await;
            *lock(&host.inner.enrolling) = None;
            match result {
                Ok(_) => host.inner.joined.notify_one(),
                Err(error) => {
                    warn!(error = %format!("{error:#}"), "joining with the code did not finish");
                    *lock(&host.inner.enroll_error) = Some(format!("{error:#}"));
                }
            }
        });
        *enrolling = Some(Enrolling {
            code: None,
            task: task.abort_handle(),
        });
        Ok(())
    }

    /// Stops showing a code.
    pub fn cancel_code(&self) {
        if let Some(enrolling) = lock(&self.inner.enrolling).take() {
            enrolling.task.abort();
        }
    }

    /// Joins with a one-time key created in the app.
    pub async fn join_with_key(&self, key: &str) -> Result<AccountView, HostError> {
        let config = &self.inner.config;
        if let Some(saved) = SavedNode::load(&config.credentials_path())? {
            return Err(HostError::AlreadyJoined(saved.credentials.owner_name));
        }
        self.cancel_code();
        let saved = enroll::join(config, &self.identity(), Some(key), |_| {})
            .await
            .map_err(|error| HostError::Enroll(format!("{error:#}")))?;
        *lock(&self.inner.enroll_error) = None;
        self.inner.joined.notify_one();
        Ok(account_view(&saved))
    }

    // ------------------------------------------------------------ services

    pub fn services(&self) -> Result<Vec<ListedService>, HostError> {
        Ok(self.inner.source.load(&self.config_services())?.list())
    }

    /// Refuses a target on this machine at the management page's port.
    fn check_target(&self, target: &str) -> Result<(), ServiceError> {
        let ports = lock(&self.inner.guarded_ports).clone();
        let Some(port) = services::target_port(target) else {
            return Ok(());
        };
        if !ports.contains(&port) {
            return Ok(());
        }
        let host = target
            .rsplit_once(':')
            .map_or("", |(host, _)| host)
            .trim_start_matches('[')
            .trim_end_matches(']');
        let own = netinfo::primary_ips();
        let local = host.eq_ignore_ascii_case("localhost")
            || host
                .parse::<std::net::IpAddr>()
                .is_ok_and(|ip| netinfo::is_this_machine(ip, &own));
        if local {
            return Err(ServiceError::Refused(
                "this target is the node's own management page".into(),
            ));
        }
        Ok(())
    }

    fn modify<T>(
        &self,
        change: impl FnOnce(&mut services::Registry) -> Result<T, ServiceError>,
    ) -> Result<T, HostError> {
        let config = self.config_services();
        let (value, _) = services::modify(&self.inner.config.data_dir, &config, change)??;
        *lock(&self.inner.applied) = self.inner.source.stamp();
        self.apply_services()?;
        Ok(value)
    }

    pub fn add_service(&self, new: NewService) -> Result<ManagedService, HostError> {
        self.check_target(&new.target)?;
        self.modify(|registry| registry.add(new, unix_now()))
    }

    pub fn update_service(
        &self,
        id_or_name: &str,
        patch: ServicePatch,
    ) -> Result<ManagedService, HostError> {
        if let Some(target) = &patch.target {
            self.check_target(target)?;
        }
        self.modify(|registry| registry.update(id_or_name, patch))
    }

    pub fn remove_service(&self, id_or_name: &str) -> Result<ManagedService, HostError> {
        self.modify(|registry| registry.remove(id_or_name))
    }

    // ------------------------------------------------------------ status

    pub fn lock_view(&self) -> LockView {
        let config = &self.inner.config;
        match LockState::load(&config.lock_path()) {
            Ok(Some(state)) => LockView {
                locked: state.is_locked(),
                keys: state.keys.iter().map(fingerprint).collect(),
                generation: state.generation,
                first_lock_until: state.first_lock_open(unix_now()),
            },
            _ => LockView {
                locked: config.lock.is_on(),
                keys: config.lock.keys.iter().map(fingerprint).collect(),
                generation: 0,
                first_lock_until: None,
            },
        }
    }

    pub fn status(&self) -> HostStatus {
        let config = &self.inner.config;
        let account = SavedNode::load(&config.credentials_path())
            .ok()
            .flatten()
            .map(|saved| account_view(&saved));
        let (node_status, network) = match lock(&self.inner.node).as_ref() {
            Some(node) => (Some(node.status()), node.network()),
            None => (None, NetworkSummary::default()),
        };
        let status = node_status.clone().unwrap_or_default();
        let latency = |url: &str| {
            network
                .relays
                .iter()
                .find(|relay| relay.url.trim_end_matches('/') == url.trim_end_matches('/'))
                .map(|relay| relay.rtt_ms)
        };
        let relays = status
            .relays
            .iter()
            .map(|url| RelayView {
                url: url.clone(),
                rtt_ms: latency(url),
                home: status.home_relay.as_deref() == Some(url.as_str()),
            })
            .collect();
        let services = self
            .services()
            .map(|list| list.iter().filter(|listed| !listed.shadowed).count())
            .unwrap_or(0);
        HostStatus {
            version: env!("CARGO_PKG_VERSION").to_owned(),
            node_key: self.inner.key.to_string(),
            name: config.display_name(),
            control_url: config.control_url.clone(),
            data_dir: config.data_dir.display().to_string(),
            account,
            enrolling: lock(&self.inner.enrolling)
                .as_ref()
                .and_then(|enrolling| enrolling.code.clone()),
            enroll_error: lock(&self.inner.enroll_error).clone(),
            running: node_status.is_some(),
            online: status.synced && !status.suspended && status.home_relay.is_some(),
            suspended: status.suspended,
            last_sync_at: status.last_sync_at,
            home_relay: status.home_relay.clone(),
            relays,
            tunnels: status.tunnels,
            network,
            lock: self.lock_view(),
            services,
            web: lock(&self.inner.web).clone(),
            update: self.inner.update.view(),
            now: unix_now(),
        }
    }
}

fn account_view(saved: &SavedNode) -> AccountView {
    AccountView {
        owner_name: saved.credentials.owner_name.clone(),
        control_url: saved.control_url.clone(),
        device_id: saved.credentials.device_id.clone(),
        enrolled_at: saved.enrolled_at,
        enrolled_with: saved.enrolled_with,
    }
}

/// Lock keys an installer left in the data directory, one or more per line
/// or separated by commas.
fn read_lock_keys_file(data_dir: &Path) -> anyhow::Result<Vec<EndpointKey>> {
    let path = data_dir.join(LOCK_KEYS_FILE);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => anyhow::bail!("cannot read {}: {error}", path.display()),
    };
    let joined = text.split_whitespace().collect::<Vec<_>>().join(",");
    if joined.trim_matches(',').is_empty() {
        return Ok(Vec::new());
    }
    // A list that does not parse must not leave the node unlocked.
    let keys = parse_keys(&joined)
        .map_err(|error| anyhow::anyhow!("{} is not valid: {error}", path.display()))?;
    check_key_count(&keys)?;
    Ok(keys)
}
