//! UniFFI bindings for running a Palveni Connect home node inside an app
//! (Android foreground service).
//!
//! Reuses `palveni-connect-node`'s `NodeHost`, service registry, lock state,
//! enrollment flows, service probing and log tail directly — keeping full
//! parity with Linux / macOS / NAS nodes without any CLI, TUI or HTTP server
//! overhead.

use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use palveni_connect_node::config::{
    DEFAULT_CONTROL_URL, DEFAULT_SERVER_KEY, LockConfig, NodeConfig, UpdateConfig, WebConfig,
};
use palveni_connect_node::control::ControlClient;
use palveni_connect_node::enroll::{EnrollMethod, SavedNode};
use palveni_connect_node::host::{
    AccountView, HostConfig, HostError, HostStatus, LockView, NodeHost, RelayView, ShownCode,
};
use palveni_connect_node::logs::{self, LogLine, LogTail};
use palveni_connect_node::node::{NetworkSummary, NodeOptions};
use palveni_connect_node::probe::{self, Found};
use palveni_connect_node::services::{ListedService, ManagedService, NewService, ServicePatch};
use palveni_connect_node::update::{self, InstallKind, UpdateView};
use palveni_connect_proto::lock::parse_keys;
use palveni_connect_proto::{EndpointKey, SecretIdentity};
use tokio::runtime::{Builder as RuntimeBuilder, Runtime};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use tracing::{error, info};

uniffi::setup_scaffolding!("palveni_node_ffi");

// ------------------------------------------------------------------ errors

#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum NodeFfiError {
    #[error("{reason}")]
    Invalid { reason: String },
    #[error("{reason}")]
    Conflict { code: String, reason: String },
    #[error("{reason}")]
    NotFound { reason: String },
    #[error("{reason}")]
    Enroll { reason: String },
    #[error("{reason}")]
    Internal { reason: String },
}

impl From<HostError> for NodeFfiError {
    fn from(error: HostError) -> Self {
        match error.code() {
            "not_found" => Self::NotFound {
                reason: error.to_string(),
            },
            "name_taken" | "id_taken" | "already_joined" | "in_node_toml" => Self::Conflict {
                code: error.code().to_owned(),
                reason: error.to_string(),
            },
            "enroll_failed" => Self::Enroll {
                reason: error.to_string(),
            },
            "update_failed" => Self::Internal {
                reason: error.to_string(),
            },
            "invalid" | "refused" | "too_many" => Self::Invalid {
                reason: error.to_string(),
            },
            _ => Self::Internal {
                reason: error.to_string(),
            },
        }
    }
}

fn invalid(reason: impl Into<String>) -> NodeFfiError {
    NodeFfiError::Invalid {
        reason: reason.into(),
    }
}

fn internal(reason: impl Into<String>) -> NodeFfiError {
    NodeFfiError::Internal {
        reason: reason.into(),
    }
}

// ----------------------------------------------------------------- records

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct NodeSettingsInput {
    pub control_url: String,
    /// Optional 64-hex signing key pinning the control server.
    pub server_key: Option<String>,
    /// Display name shown in apps (e.g. "Bedroom Pixel" or device model).
    pub name: Option<String>,
    /// Fixed UDP port for direct connections; 0 lets the OS choose.
    pub port: u16,
    /// Optional explicit unicast host IPs to bind; empty for automatic.
    pub bind_ips: Vec<String>,
    /// Optional OS DNS servers (populated on Android from ConnectivityManager
    /// so relay hostnames resolve via local ISP/router DNS without JNI).
    pub dns_servers: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct NodeShownCode {
    pub short_code: Option<String>,
    pub full_code: String,
    pub expires_at: u64,
}

impl From<ShownCode> for NodeShownCode {
    fn from(code: ShownCode) -> Self {
        Self {
            short_code: code.short,
            full_code: code.full,
            expires_at: code.expires_at,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct NodeAccountInfo {
    pub owner_name: String,
    pub control_url: String,
    pub device_id: String,
    pub enrolled_at: Option<u64>,
    pub enrolled_with: Option<String>,
}

impl From<AccountView> for NodeAccountInfo {
    fn from(account: AccountView) -> Self {
        Self {
            owner_name: account.owner_name,
            control_url: account.control_url,
            device_id: account.device_id,
            enrolled_at: account.enrolled_at,
            enrolled_with: account.enrolled_with.map(|method| match method {
                EnrollMethod::Code => "code".to_owned(),
                EnrollMethod::Key => "key".to_owned(),
            }),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct NodeRelayInfo {
    pub url: String,
    pub rtt_ms: Option<u32>,
    pub is_home: bool,
}

impl From<RelayView> for NodeRelayInfo {
    fn from(relay: RelayView) -> Self {
        Self {
            url: relay.url,
            rtt_ms: relay.rtt_ms,
            is_home: relay.home,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct NodeNetworkInfo {
    pub udp_v4: bool,
    pub udp_v6: bool,
    pub mapping_varies: Option<bool>,
    pub measured_at: Option<u64>,
}

impl From<NetworkSummary> for NodeNetworkInfo {
    fn from(summary: NetworkSummary) -> Self {
        Self {
            udp_v4: summary.udp_v4,
            udp_v6: summary.udp_v6,
            mapping_varies: summary.mapping_varies,
            measured_at: summary.measured_at,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct NodeLockInfo {
    pub locked: bool,
    pub keys: Vec<String>,
    pub generation: u64,
    pub first_lock_until: Option<u64>,
}

impl From<LockView> for NodeLockInfo {
    fn from(lock: LockView) -> Self {
        Self {
            locked: lock.locked,
            keys: lock.keys,
            generation: lock.generation,
            first_lock_until: lock.first_lock_until,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct NodeUpdateInfo {
    pub current_version: String,
    pub latest_version: Option<String>,
    pub update_available: bool,
    pub release_url: Option<String>,
    pub asset_name: Option<String>,
    pub asset_url: Option<String>,
    pub install_kind: String,
    pub can_self_update: bool,
    pub auto_update: bool,
    pub checking: bool,
    pub applying: bool,
    pub last_checked_at: Option<u64>,
    pub last_error: Option<String>,
    pub pending_restart_version: Option<String>,
    pub manual_command: Option<String>,
}

impl From<UpdateView> for NodeUpdateInfo {
    fn from(view: UpdateView) -> Self {
        let kind = match view.install_kind {
            InstallKind::Standalone => "standalone",
            InstallKind::Systemd => "systemd",
            InstallKind::Launchd => "launchd",
            InstallKind::MacosApp => "macos_app",
            InstallKind::WindowsApp => "windows_app",
            InstallKind::Container => "container",
            InstallKind::Synology => "synology",
            InstallKind::Fnos => "fnos",
            InstallKind::Android => "android",
        };
        Self {
            current_version: view.current_version,
            latest_version: view.latest_version,
            update_available: view.update_available,
            release_url: view.release_url,
            asset_name: view.asset_name,
            asset_url: view.asset_url,
            install_kind: kind.to_owned(),
            can_self_update: view.can_self_update,
            auto_update: view.auto_update,
            checking: view.checking,
            applying: view.applying,
            last_checked_at: view.last_checked_at,
            last_error: view.last_error,
            pending_restart_version: view.pending_restart_version,
            manual_command: view.manual_command,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct NodeStatusSnapshot {
    pub version: String,
    pub node_key: String,
    pub name: String,
    pub control_url: String,
    pub data_dir: String,
    pub account: Option<NodeAccountInfo>,
    pub enrolling: Option<NodeShownCode>,
    pub enroll_error: Option<String>,
    /// True while the background host task is active (waiting to join or running).
    pub service_running: bool,
    /// True once enrolled and the QUIC tunnel node itself is running.
    pub running: bool,
    pub online: bool,
    pub suspended: bool,
    pub last_sync_at: Option<u64>,
    pub home_relay: Option<String>,
    pub relays: Vec<NodeRelayInfo>,
    pub tunnels: u32,
    pub network: NodeNetworkInfo,
    pub lock: NodeLockInfo,
    pub services_count: u32,
    pub update: NodeUpdateInfo,
    pub now: u64,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct NodeServiceItem {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub target: String,
    pub from_config: bool,
    pub shadowed: bool,
}

impl From<ListedService> for NodeServiceItem {
    fn from(service: ListedService) -> Self {
        Self {
            id: service.id,
            name: service.name,
            kind: service.kind,
            target: service.target,
            from_config: service.source == palveni_connect_node::services::Source::Config,
            shadowed: service.shadowed,
        }
    }
}

impl From<ManagedService> for NodeServiceItem {
    fn from(service: ManagedService) -> Self {
        Self {
            id: service.id,
            name: service.name,
            kind: service.kind,
            target: service.target,
            from_config: false,
            shadowed: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct NodeProbedService {
    pub name: String,
    pub kind: String,
    pub target: String,
}

impl From<Found> for NodeProbedService {
    fn from(found: Found) -> Self {
        Self {
            name: found.name,
            kind: found.kind,
            target: found.target,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct NodeLogLine {
    pub seq: u64,
    pub line: String,
}

impl From<LogLine> for NodeLogLine {
    fn from(line: LogLine) -> Self {
        Self {
            seq: line.seq,
            line: line.line,
        }
    }
}

// ------------------------------------------------------------ top-level fn

#[uniffi::export]
pub fn default_control_url() -> String {
    DEFAULT_CONTROL_URL.to_owned()
}

#[uniffi::export]
pub fn default_server_key() -> String {
    DEFAULT_SERVER_KEY.to_owned()
}

#[uniffi::export]
pub fn validate_node_settings(settings: NodeSettingsInput) -> Result<(), NodeFfiError> {
    let scratch = std::env::temp_dir().join("palveni-node-validate");
    let _ = build_node_config(&scratch, &settings)?;
    Ok(())
}

/// Returns the control server URL saved in `node.json`, if this data
/// directory has already joined an account.
#[uniffi::export]
pub fn load_enrolled_control_url(data_dir: String) -> Option<String> {
    let path = PathBuf::from(data_dir).join("node.json");
    SavedNode::load(&path)
        .ok()
        .flatten()
        .map(|saved| saved.control_url)
}

/// Queries `<control_url>/v1/info` so users setting up a custom control
/// server can inspect and pin its signing key before joining.
#[uniffi::export(async_runtime = "tokio")]
pub async fn fetch_control_server_key(control_url: String) -> Result<String, NodeFfiError> {
    let trimmed = control_url.trim().trim_end_matches('/');
    if !palveni_connect_node::config::secure_or_loopback(trimmed) {
        return Err(invalid(
            "control server URL must start with https:// (plain http:// only for localhost)",
        ));
    }
    let client = ControlClient::new(trimmed).map_err(|error| invalid(error.to_string()))?;
    let info = client
        .info()
        .await
        .map_err(|error| internal(format!("{error:#}")))?;
    Ok(info.server_key.to_string())
}

// --------------------------------------------------------------- controller

fn build_node_config(
    data_dir: &Path,
    settings: &NodeSettingsInput,
) -> Result<NodeConfig, NodeFfiError> {
    let control_url = settings.control_url.trim().trim_end_matches('/').to_owned();
    let server_key = match settings
        .server_key
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        Some(raw) => Some(
            raw.parse::<EndpointKey>()
                .map_err(|_| invalid("server key must be 64 hex characters"))?,
        ),
        None => None,
    };
    let name = settings
        .name
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned);
    let mut bind = Vec::with_capacity(settings.bind_ips.len());
    for raw in &settings.bind_ips {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let ip = trimmed
            .parse::<IpAddr>()
            .map_err(|_| invalid(format!("`{trimmed}` is not a valid IP address")))?;
        bind.push(ip);
    }
    let config = NodeConfig {
        control_url,
        data_dir: data_dir.to_path_buf(),
        name,
        port: settings.port,
        bind,
        services: Vec::new(),
        lock: LockConfig::default(),
        server_key,
        web: WebConfig::default(),
        update: UpdateConfig::default(),
    };
    config
        .validate()
        .map_err(|error| invalid(format!("{error:#}")))?;
    Ok(config)
}

fn build_host(
    data_dir: &Path,
    settings: &NodeSettingsInput,
    logs: LogTail,
) -> Result<NodeHost, NodeFfiError> {
    std::fs::create_dir_all(data_dir).map_err(|error| {
        internal(format!(
            "cannot create data dir {}: {error}",
            data_dir.display()
        ))
    })?;
    let config = build_node_config(data_dir, settings)?;
    let identity = SecretIdentity::load_or_create(&config.key_path())
        .map_err(|error| internal(format!("cannot load node key: {error:#}")))?;
    let dns_servers: Vec<IpAddr> = settings
        .dns_servers
        .iter()
        .filter_map(|raw| raw.trim().parse::<IpAddr>().ok())
        .filter(|ip| !ip.is_unspecified() && !ip.is_multicast())
        .collect();
    let options = NodeOptions {
        dns_servers,
        ..NodeOptions::default()
    };
    Ok(NodeHost::new(HostConfig {
        config_path: None,
        config,
        identity,
        lock_keys: Vec::new(),
        enroll_key: None,
        options,
        logs,
    }))
}

struct ControllerState {
    host: NodeHost,
    settings: NodeSettingsInput,
    auto_update: bool,
    shutdown: Option<CancellationToken>,
    run_task: Option<JoinHandle<()>>,
    last_error: Option<String>,
}

impl ControllerState {
    fn is_active(&self) -> bool {
        self.run_task
            .as_ref()
            .is_some_and(|handle| !handle.is_finished())
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(uniffi::Object)]
pub struct PalveniNodeController {
    runtime: Runtime,
    data_dir: PathBuf,
    logs: LogTail,
    state: Arc<Mutex<ControllerState>>,
}

impl PalveniNodeController {
    fn stop_locked(&self) {
        let (shutdown, handle) = {
            let mut state = lock(&self.state);
            state.host.cancel_code();
            (state.shutdown.take(), state.run_task.take())
        };
        if let Some(token) = shutdown {
            token.cancel();
        }
        if let Some(handle) = handle {
            self.runtime.block_on(async move {
                let _ = tokio::time::timeout(Duration::from_secs(5), handle).await;
            });
        }
    }

    fn current_host(&self) -> NodeHost {
        lock(&self.state).host.clone()
    }
}

impl Drop for PalveniNodeController {
    fn drop(&mut self) {
        let mut state = lock(&self.state);
        state.host.cancel_code();
        if let Some(token) = state.shutdown.take() {
            token.cancel();
        }
    }
}

#[uniffi::export(async_runtime = "tokio")]
impl PalveniNodeController {
    #[uniffi::constructor]
    pub fn new(data_dir: String, settings: NodeSettingsInput) -> Result<Arc<Self>, NodeFfiError> {
        update::cleanup_stale_files();
        let data_dir = PathBuf::from(data_dir);
        std::fs::create_dir_all(&data_dir).map_err(|error| {
            internal(format!(
                "cannot create data dir {}: {error}",
                data_dir.display()
            ))
        })?;
        let logs = logs::init_shared(Some(&data_dir.join("node.log")));
        let host = build_host(&data_dir, &settings, logs.clone())?;
        let runtime = RuntimeBuilder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .thread_name("palveni-node")
            .build()
            .map_err(|error| internal(format!("cannot create node runtime: {error}")))?;
        Ok(Arc::new(Self {
            runtime,
            data_dir,
            logs,
            state: Arc::new(Mutex::new(ControllerState {
                host,
                settings,
                auto_update: false,
                shutdown: None,
                run_task: None,
                last_error: None,
            })),
        }))
    }

    /// Starts the node host loop (waits to join if unenrolled, serves tunnels
    /// once enrolled). Idempotent while already running.
    pub fn start(&self) -> Result<(), NodeFfiError> {
        let mut state = lock(&self.state);
        if state.is_active() {
            return Ok(());
        }
        state.last_error = None;
        let host = state.host.clone();
        let shutdown = CancellationToken::new();
        let run_shutdown = shutdown.clone();
        let shared_state = Arc::clone(&self.state);
        let handle = self.runtime.spawn(async move {
            info!(
                control_url = %host.config().control_url,
                name = %host.config().display_name(),
                "starting embedded palveni home node"
            );
            if let Err(error) = host.run(run_shutdown).await {
                let message = format!("{error:#}");
                error!(error = %message, "embedded palveni home node stopped with error");
                lock(&shared_state).last_error = Some(message);
            } else {
                info!("embedded palveni home node stopped");
            }
        });
        state.shutdown = Some(shutdown);
        state.run_task = Some(handle);
        Ok(())
    }

    /// Stops the running node cleanly.
    pub fn stop(&self) {
        self.stop_locked();
    }

    /// Applies updated control server / node name / port / bind settings.
    /// Stops first if currently active and restarts automatically if `restart` is true.
    pub fn reconfigure(
        &self,
        settings: NodeSettingsInput,
        restart: bool,
    ) -> Result<(), NodeFfiError> {
        // Validate before disrupting a running node.
        let _ = build_node_config(&self.data_dir, &settings)?;
        let was_running = lock(&self.state).is_active();
        self.stop_locked();
        let next_host = build_host(&self.data_dir, &settings, self.logs.clone())?;
        {
            let mut state = lock(&self.state);
            next_host.set_auto_update(state.auto_update);
            state.host = next_host;
            state.settings = settings;
            state.last_error = None;
        }
        if restart || was_running {
            self.start()?;
        }
        Ok(())
    }

    pub fn is_service_running(&self) -> bool {
        lock(&self.state).is_active()
    }

    pub fn status(&self) -> NodeStatusSnapshot {
        let (host, service_running, last_error) = {
            let state = lock(&self.state);
            (
                state.host.clone(),
                state.is_active(),
                state.last_error.clone(),
            )
        };
        let status: HostStatus = host.status();
        NodeStatusSnapshot {
            version: status.version,
            node_key: status.node_key,
            name: status.name,
            control_url: status.control_url,
            data_dir: status.data_dir,
            account: status.account.map(Into::into),
            enrolling: status.enrolling.map(Into::into),
            enroll_error: status.enroll_error,
            service_running,
            running: status.running,
            online: status.online,
            suspended: status.suspended,
            last_sync_at: status.last_sync_at,
            home_relay: status.home_relay,
            relays: status.relays.into_iter().map(Into::into).collect(),
            tunnels: u32::try_from(status.tunnels).unwrap_or(u32::MAX),
            network: status.network.into(),
            lock: status.lock.into(),
            services_count: u32::try_from(status.services).unwrap_or(u32::MAX),
            update: status.update.into(),
            now: status.now,
            last_error,
        }
    }

    /// Triggers immediate STUN/relay path recovery and control-server sync
    /// after an OS network switch, DHCP renewal or Doze wake-up.
    pub fn notify_network_changed(&self) {
        self.current_host().notify_network_changed();
    }

    /// Starts the device-code enrollment flow; poll `status().enrolling` to
    /// display the short & full codes.
    pub fn start_enroll_code(&self) -> Result<(), NodeFfiError> {
        let host = self.current_host();
        let _guard = self.runtime.enter();
        host.start_code().map_err(Into::into)
    }

    pub fn cancel_enroll_code(&self) {
        self.current_host().cancel_code();
    }

    pub async fn join_with_key(&self, key: String) -> Result<NodeAccountInfo, NodeFfiError> {
        let host = self.current_host();
        let joined = self
            .runtime
            .spawn(async move { host.join_with_key(&key).await })
            .await
            .map_err(|error| internal(format!("join task failed: {error}")))?
            .map_err(NodeFfiError::from)?;
        Ok(joined.into())
    }

    /// Leaves the current account by removing `node.key`, `node.json` and
    /// `lock.json`, then creates a fresh identity ready for re-enrollment or
    /// switching to another control server.
    pub fn reset_account(&self) -> Result<(), NodeFfiError> {
        self.stop_locked();
        for name in ["node.key", "node.json", "lock.json"] {
            let path = self.data_dir.join(name);
            match std::fs::remove_file(&path) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => {
                    return Err(internal(format!(
                        "cannot remove {}: {error}",
                        path.display()
                    )));
                }
            }
        }
        let settings = lock(&self.state).settings.clone();
        let next_host = build_host(&self.data_dir, &settings, self.logs.clone())?;
        let mut state = lock(&self.state);
        next_host.set_auto_update(state.auto_update);
        state.host = next_host;
        state.last_error = None;
        Ok(())
    }

    pub fn list_services(&self) -> Result<Vec<NodeServiceItem>, NodeFfiError> {
        let list = self.current_host().services()?;
        Ok(list.into_iter().map(Into::into).collect())
    }

    pub fn add_service(
        &self,
        name: String,
        target: String,
        kind: Option<String>,
        id: Option<String>,
    ) -> Result<NodeServiceItem, NodeFfiError> {
        let created = self.current_host().add_service(NewService {
            name,
            target,
            kind: kind.filter(|value| !value.trim().is_empty()),
            id: id.filter(|value| !value.trim().is_empty()),
        })?;
        Ok(created.into())
    }

    pub fn update_service(
        &self,
        id_or_name: String,
        name: Option<String>,
        target: Option<String>,
        kind: Option<String>,
    ) -> Result<NodeServiceItem, NodeFfiError> {
        let updated = self.current_host().update_service(
            &id_or_name,
            ServicePatch {
                name: name.filter(|value| !value.trim().is_empty()),
                target: target.filter(|value| !value.trim().is_empty()),
                kind: kind.filter(|value| !value.trim().is_empty()),
            },
        )?;
        Ok(updated.into())
    }

    pub fn remove_service(&self, id_or_name: String) -> Result<NodeServiceItem, NodeFfiError> {
        let removed = self.current_host().remove_service(&id_or_name)?;
        Ok(removed.into())
    }

    pub async fn probe_local_services(&self) -> Result<Vec<NodeProbedService>, NodeFfiError> {
        let host = self.current_host();
        let existing: Vec<String> = host
            .services()?
            .into_iter()
            .map(|listed| listed.target)
            .collect();
        let found = self
            .runtime
            .spawn(async move {
                let mut list = probe::probe().await;
                list.retain(|item| !existing.contains(&item.target));
                list
            })
            .await
            .map_err(|error| internal(format!("probe task failed: {error}")))?;
        Ok(found.into_iter().map(Into::into).collect())
    }

    pub async fn probe_host_services(
        &self,
        target_host: String,
    ) -> Result<Vec<NodeProbedService>, NodeFfiError> {
        let host = self.current_host();
        let existing: Vec<String> = host
            .services()?
            .into_iter()
            .map(|listed| listed.target)
            .collect();
        let found = self
            .runtime
            .spawn(async move {
                let mut list = probe::probe_host(&target_host).await?;
                list.retain(|item| !existing.contains(&item.target));
                Ok::<Vec<Found>, String>(list)
            })
            .await
            .map_err(|error| internal(format!("probe task failed: {error}")))?
            .map_err(invalid)?;
        Ok(found.into_iter().map(Into::into).collect())
    }

    pub fn lock_status(&self) -> NodeLockInfo {
        self.current_host().lock_view().into()
    }

    /// Sets the node lock keys (each a 64-hex public key) locally on this device.
    pub fn set_lock_keys(&self, raw_keys: Vec<String>) -> Result<NodeLockInfo, NodeFfiError> {
        let joined = raw_keys
            .into_iter()
            .flat_map(|item| {
                item.split(|c: char| c == ',' || c.is_whitespace())
                    .map(str::to_owned)
                    .collect::<Vec<_>>()
            })
            .filter(|item| !item.is_empty())
            .collect::<Vec<_>>()
            .join(",");
        if joined.is_empty() {
            return Err(invalid("enter at least one 64-hex lock public key"));
        }
        let keys = parse_keys(&joined).map_err(|error| invalid(error.to_string()))?;
        let view = self.current_host().set_lock_keys(keys)?;
        Ok(view.into())
    }

    pub fn reset_lock(&self) -> Result<NodeLockInfo, NodeFfiError> {
        let view = self.current_host().reset_lock()?;
        Ok(view.into())
    }

    pub fn logs_since(&self, after: u64, limit: u32) -> Vec<NodeLogLine> {
        let max = usize::try_from(limit).unwrap_or(500).min(logs::TAIL_LINES);
        self.logs
            .since(after, max)
            .into_iter()
            .map(Into::into)
            .collect()
    }

    pub fn update_status(&self) -> NodeUpdateInfo {
        self.current_host().update_view().into()
    }

    pub fn set_auto_update(&self, enabled: bool) {
        let state = lock(&self.state);
        state.host.set_auto_update(enabled);
        drop(state);
        lock(&self.state).auto_update = enabled;
    }

    pub async fn check_update(&self) -> Result<NodeUpdateInfo, NodeFfiError> {
        let host = self.current_host();
        let checked = self
            .runtime
            .spawn(async move { host.check_update().await })
            .await
            .map_err(|error| internal(format!("update check failed: {error}")))?
            .map_err(NodeFfiError::from)?;
        Ok(checked.into())
    }

    pub async fn apply_update(&self) -> Result<NodeUpdateInfo, NodeFfiError> {
        let host = self.current_host();
        let applied = self
            .runtime
            .spawn(async move { host.apply_update().await })
            .await
            .map_err(|error| internal(format!("update apply failed: {error}")))?
            .map_err(NodeFfiError::from)?;
        Ok(applied.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn default_settings() -> NodeSettingsInput {
        NodeSettingsInput {
            control_url: default_control_url(),
            server_key: Some(default_server_key()),
            name: Some("Android Test Node".to_owned()),
            port: 0,
            bind_ips: Vec::new(),
            dns_servers: vec!["223.5.5.5".to_owned()],
        }
    }

    #[test]
    fn validates_default_and_custom_settings() {
        assert!(validate_node_settings(default_settings()).is_ok());
        assert!(
            validate_node_settings(NodeSettingsInput {
                control_url: "https://my-server.example.com".to_owned(),
                server_key: None,
                name: Some("客厅旧手机".to_owned()),
                port: 41641,
                bind_ips: vec!["192.168.1.50".to_owned()],
                dns_servers: Vec::new(),
            })
            .is_ok()
        );
        assert!(
            validate_node_settings(NodeSettingsInput {
                control_url: "http://example.com".to_owned(),
                server_key: None,
                name: None,
                port: 0,
                bind_ips: Vec::new(),
                dns_servers: Vec::new(),
            })
            .is_err()
        );
        assert!(
            validate_node_settings(NodeSettingsInput {
                control_url: "https://example.com".to_owned(),
                server_key: Some("not-a-hex-key".to_owned()),
                name: None,
                port: 0,
                bind_ips: Vec::new(),
                dns_servers: Vec::new(),
            })
            .is_err()
        );
    }

    #[test]
    fn controller_manages_services_lock_reconfigure_and_reset() {
        let dir = tempfile::tempdir().expect("tempdir");
        let controller =
            PalveniNodeController::new(dir.path().display().to_string(), default_settings())
                .expect("controller");

        let initial = controller.status();
        assert_eq!(initial.control_url, DEFAULT_CONTROL_URL);
        assert_eq!(initial.name, "Android Test Node");
        assert!(!initial.service_running);
        assert!(!initial.running);
        assert!(!initial.lock.locked);

        let added = controller
            .add_service(
                "客厅影视".to_owned(),
                "192.168.1.10:8096".to_owned(),
                None,
                None,
            )
            .expect("add service");
        assert_eq!(added.kind, "http");
        assert_eq!(controller.list_services().expect("list").len(), 1);

        let renamed = controller
            .update_service(
                added.id.clone(),
                Some("Jellyfin 客厅".to_owned()),
                Some("192.168.1.10:8920".to_owned()),
                Some("https".to_owned()),
            )
            .expect("update service");
        assert_eq!(renamed.name, "Jellyfin 客厅");
        assert_eq!(renamed.target, "192.168.1.10:8920");

        let lock_key = SecretIdentity::generate()
            .expect("key")
            .public()
            .to_string();
        let locked = controller
            .set_lock_keys(vec![lock_key])
            .expect("set lock keys");
        assert!(locked.locked);
        assert_eq!(locked.keys.len(), 1);

        let unlocked = controller.reset_lock().expect("reset lock");
        assert!(!unlocked.locked);
        assert!(unlocked.first_lock_until.is_some());

        controller
            .reconfigure(
                NodeSettingsInput {
                    control_url: "https://custom.example.com".to_owned(),
                    server_key: None,
                    name: Some("自建节点".to_owned()),
                    port: 41641,
                    bind_ips: Vec::new(),
                    dns_servers: Vec::new(),
                },
                false,
            )
            .expect("reconfigure");
        let updated = controller.status();
        assert_eq!(updated.control_url, "https://custom.example.com");
        assert_eq!(updated.name, "自建节点");

        let old_key = updated.node_key.clone();
        controller.reset_account().expect("reset account");
        let after_reset = controller.status();
        assert_ne!(after_reset.node_key, old_key);
        assert!(after_reset.account.is_none());

        controller.remove_service(added.id).expect("remove service");
        assert!(controller.list_services().expect("list").is_empty());
    }
}
