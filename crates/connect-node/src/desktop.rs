//! Embedded JSON-line controller over standard input/output for native
//! desktop frontends (such as the Windows system-tray application).
//!
//! Each line on standard input is one JSON request (`{"id":1,"cmd":"status"}`)
//! and produces one JSON response line on standard output with matching `id`.
//! When standard input reaches EOF (for instance if the GUI frontend exits),
//! the embedded node shuts down cleanly before the process terminates.

use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use anyhow::Context as _;
use palveni_connect_proto::lock::parse_keys;
use palveni_connect_proto::{EndpointKey, SecretIdentity};
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufRead, AsyncBufReadExt as _, BufReader};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use tracing::{error, info};

use crate::api::{self, Access, ApiState};
use crate::config::{
    DEFAULT_CONTROL_URL, DEFAULT_SERVER_KEY, LockConfig, NodeConfig, UpdateConfig, WebConfig,
    secure_or_loopback,
};
use crate::control::ControlClient;
use crate::enroll::SavedNode;
use crate::host::{AccountView, HostConfig, HostError, HostStatus, LockView, NodeHost};
use crate::logs::{self, LogLine, LogTail};
use crate::node::NodeOptions;
use crate::probe::{self, Found};
use crate::services::{ListedService, ManagedService, NewService, ServicePatch};
use crate::{local, webserver};

const SETTINGS_FILE: &str = "desktop-settings.json";

fn default_true() -> bool {
    true
}

fn default_log_limit() -> usize {
    400
}

fn lock_mutex<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DesktopSettings {
    pub control_url: String,
    #[serde(default)]
    pub server_key: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub port: u16,
    #[serde(default)]
    pub bind_ips: Vec<String>,
    #[serde(default = "default_true")]
    pub auto_start_node: bool,
    #[serde(default)]
    pub auto_update: bool,
}

impl DesktopSettings {
    pub fn load_or_default(data_dir: &Path) -> Self {
        let settings_path = data_dir.join(SETTINGS_FILE);
        if let Ok(raw) = std::fs::read_to_string(&settings_path)
            && let Ok(parsed) = serde_json::from_str::<Self>(&raw)
        {
            return parsed;
        }
        if let Ok(Some(saved)) = SavedNode::load(&data_dir.join("node.json")) {
            return Self {
                control_url: saved.control_url,
                server_key: Some(saved.credentials.server_key.to_string()),
                name: None,
                port: 0,
                bind_ips: Vec::new(),
                auto_start_node: true,
                auto_update: false,
            };
        }
        Self {
            control_url: DEFAULT_CONTROL_URL.to_owned(),
            server_key: Some(DEFAULT_SERVER_KEY.to_owned()),
            name: None,
            port: 0,
            bind_ips: Vec::new(),
            auto_start_node: true,
            auto_update: false,
        }
    }

    pub fn save(&self, data_dir: &Path) -> Result<(), DesktopRpcError> {
        let bytes = serde_json::to_vec_pretty(self)
            .map_err(|err| DesktopRpcError::internal(err.to_string()))?;
        palveni_connect_proto::write_private_file(&data_dir.join(SETTINGS_FILE), &bytes).map_err(
            |err| {
                DesktopRpcError::internal(format!(
                    "cannot write {}: {err}",
                    data_dir.join(SETTINGS_FILE).display()
                ))
            },
        )
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DesktopStatus {
    pub service_running: bool,
    pub last_error: Option<String>,
    pub settings: DesktopSettings,
    pub service_items: Vec<ListedService>,
    #[serde(flatten)]
    pub host: HostStatus,
}

#[derive(Debug, Deserialize)]
struct RpcEnvelope {
    id: u64,
    #[serde(flatten)]
    request: DesktopRequest,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum DesktopRequest {
    Status,
    GetSettings,
    Start,
    Stop,
    Reconfigure {
        settings: DesktopSettings,
        #[serde(default = "default_true")]
        restart: bool,
    },
    NotifyNetworkChanged,
    FetchServerKey {
        control_url: String,
    },
    StartEnrollCode,
    CancelEnrollCode,
    JoinWithKey {
        key: String,
    },
    ResetAccount,
    ListServices,
    AddService {
        name: String,
        target: String,
        #[serde(default)]
        kind: Option<String>,
        #[serde(default)]
        id: Option<String>,
    },
    UpdateService {
        id_or_name: String,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        target: Option<String>,
        #[serde(default)]
        kind: Option<String>,
    },
    RemoveService {
        id_or_name: String,
    },
    ProbeLocal,
    ProbeHost {
        host: String,
    },
    LockStatus,
    SetLockKeys {
        keys: Vec<String>,
    },
    ResetLock,
    LogsSince {
        #[serde(default)]
        after: u64,
        #[serde(default = "default_log_limit")]
        limit: usize,
    },
    CheckUpdate,
    ApplyUpdate,
    Quit,
}

impl DesktopRequest {
    fn runs_in_background(&self) -> bool {
        matches!(
            self,
            Self::FetchServerKey { .. }
                | Self::JoinWithKey { .. }
                | Self::ProbeLocal
                | Self::ProbeHost { .. }
                | Self::CheckUpdate
                | Self::ApplyUpdate
        )
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RpcResponse {
    pub id: u64,
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl RpcResponse {
    fn failure(id: u64, error: DesktopRpcError) -> Self {
        Self {
            id,
            ok: false,
            result: None,
            code: Some(error.code),
            error: Some(error.message),
        }
    }
}

#[derive(Debug, Clone)]
pub struct DesktopRpcError {
    pub code: String,
    pub message: String,
}

impl DesktopRpcError {
    fn invalid(message: impl Into<String>) -> Self {
        Self {
            code: "invalid".to_owned(),
            message: message.into(),
        }
    }

    fn internal(message: impl Into<String>) -> Self {
        Self {
            code: "internal".to_owned(),
            message: message.into(),
        }
    }
}

impl From<HostError> for DesktopRpcError {
    fn from(error: HostError) -> Self {
        Self {
            code: error.code().to_owned(),
            message: error.to_string(),
        }
    }
}

fn build_node_config(
    data_dir: &Path,
    settings: &DesktopSettings,
) -> Result<NodeConfig, DesktopRpcError> {
    let control_url = settings.control_url.trim().trim_end_matches('/').to_owned();
    let server_key = match settings
        .server_key
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        Some(raw) => Some(
            raw.parse::<EndpointKey>()
                .map_err(|_| DesktopRpcError::invalid("server key must be 64 hex characters"))?,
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
            .map_err(|_| DesktopRpcError::invalid(format!("`{trimmed}` is not a valid IP")))?;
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
        update: UpdateConfig {
            auto: settings.auto_update,
            ..UpdateConfig::default()
        },
    };
    config
        .validate()
        .map_err(|error| DesktopRpcError::invalid(format!("{error:#}")))?;
    Ok(config)
}

fn build_host(
    data_dir: &Path,
    settings: &DesktopSettings,
    logs: LogTail,
) -> Result<NodeHost, DesktopRpcError> {
    std::fs::create_dir_all(data_dir).map_err(|error| {
        DesktopRpcError::internal(format!(
            "cannot create data dir {}: {error}",
            data_dir.display()
        ))
    })?;
    let config = build_node_config(data_dir, settings)?;
    let identity = SecretIdentity::load_or_create(&config.key_path())
        .map_err(|error| DesktopRpcError::internal(format!("cannot load node key: {error:#}")))?;
    Ok(NodeHost::new(HostConfig {
        config_path: None,
        config,
        identity,
        lock_keys: Vec::new(),
        enroll_key: None,
        options: NodeOptions::default(),
        logs,
    }))
}

struct ActiveRun {
    shutdown: CancellationToken,
    host_task: JoinHandle<()>,
    control_task: JoinHandle<()>,
}

impl ActiveRun {
    fn is_running(&self) -> bool {
        !self.host_task.is_finished()
    }
}

struct ControllerInner {
    host: NodeHost,
    settings: DesktopSettings,
    active: Option<ActiveRun>,
    last_error: Option<String>,
}

#[derive(Clone)]
pub struct DesktopController {
    data_dir: PathBuf,
    logs: LogTail,
    state: Arc<Mutex<ControllerInner>>,
    op_gate: Arc<tokio::sync::Mutex<()>>,
    quit: CancellationToken,
}

impl DesktopController {
    pub fn new(data_dir: PathBuf, logs: LogTail) -> anyhow::Result<Self> {
        std::fs::create_dir_all(&data_dir)
            .with_context(|| format!("cannot create {}", data_dir.display()))?;
        let mut settings = DesktopSettings::load_or_default(&data_dir);
        let host = match build_host(&data_dir, &settings, logs.clone()) {
            Ok(host) => host,
            Err(_) => {
                settings = DesktopSettings {
                    control_url: DEFAULT_CONTROL_URL.to_owned(),
                    server_key: Some(DEFAULT_SERVER_KEY.to_owned()),
                    name: None,
                    port: 0,
                    bind_ips: Vec::new(),
                    auto_start_node: true,
                    auto_update: false,
                };
                build_host(&data_dir, &settings, logs.clone())
                    .map_err(|err| anyhow::anyhow!("{}", err.message))?
            }
        };
        Ok(Self {
            data_dir,
            logs,
            state: Arc::new(Mutex::new(ControllerInner {
                host,
                settings,
                active: None,
                last_error: None,
            })),
            op_gate: Arc::new(tokio::sync::Mutex::new(())),
            quit: CancellationToken::new(),
        })
    }

    pub async fn start(&self) -> Result<(), DesktopRpcError> {
        let _guard = self.op_gate.lock().await;
        self.start_unlocked().await
    }

    async fn start_unlocked(&self) -> Result<(), DesktopRpcError> {
        let host = {
            let mut inner = lock_mutex(&self.state);
            if inner.active.as_ref().is_some_and(ActiveRun::is_running) {
                return Ok(());
            }
            inner.active = None;
            inner.last_error = None;
            inner.host.clone()
        };
        let control = local::bind_control(&self.data_dir)
            .await
            .map_err(|err| DesktopRpcError::invalid(format!("{err:#}")))?;
        let router = local::protect(
            &control,
            api::routes(ApiState {
                host: host.clone(),
                access: Access::Local,
            }),
        );
        let shutdown = CancellationToken::new();
        let control_stop = shutdown.clone();
        let control_task = tokio::spawn(async move {
            let _ = axum::serve(control, router)
                .with_graceful_shutdown(control_stop.cancelled_owned())
                .await;
        });
        tokio::spawn(webserver::supervise(host.clone(), shutdown.clone(), false));

        let run_stop = shutdown.clone();
        let shared = Arc::clone(&self.state);
        let host_task = tokio::spawn(async move {
            info!(
                control_url = %host.config().control_url,
                name = %host.config().display_name(),
                "starting desktop palveni home node"
            );
            if let Err(err) = host.run(run_stop).await {
                let msg = format!("{err:#}");
                error!(error = %msg, "desktop palveni home node stopped with error");
                lock_mutex(&shared).last_error = Some(msg);
            } else {
                info!("desktop palveni home node stopped");
            }
        });

        lock_mutex(&self.state).active = Some(ActiveRun {
            shutdown,
            host_task,
            control_task,
        });
        Ok(())
    }

    pub async fn stop(&self) {
        let _guard = self.op_gate.lock().await;
        self.stop_unlocked().await;
    }

    async fn stop_unlocked(&self) {
        let active = {
            let mut inner = lock_mutex(&self.state);
            inner.host.cancel_code();
            inner.active.take()
        };
        if let Some(active) = active {
            active.shutdown.cancel();
            let _ = tokio::time::timeout(Duration::from_secs(5), active.host_task).await;
            let _ = tokio::time::timeout(Duration::from_secs(2), active.control_task).await;
        }
        let _ = std::fs::remove_file(local::socket_path(&self.data_dir));
    }

    pub async fn reconfigure(
        &self,
        settings: DesktopSettings,
        restart: bool,
    ) -> Result<DesktopSettings, DesktopRpcError> {
        let _guard = self.op_gate.lock().await;
        let _ = build_node_config(&self.data_dir, &settings)?;
        settings.save(&self.data_dir)?;
        let was_running = lock_mutex(&self.state)
            .active
            .as_ref()
            .is_some_and(ActiveRun::is_running);
        self.stop_unlocked().await;
        let next_host = build_host(&self.data_dir, &settings, self.logs.clone())?;
        {
            let mut inner = lock_mutex(&self.state);
            inner.host = next_host;
            inner.settings = settings.clone();
            inner.last_error = None;
        }
        if restart || was_running {
            self.start_unlocked().await?;
        }
        Ok(settings)
    }

    pub async fn reset_account(&self) -> Result<(), DesktopRpcError> {
        let _guard = self.op_gate.lock().await;
        self.stop_unlocked().await;
        for name in ["node.key", "node.json", "lock.json"] {
            let path = self.data_dir.join(name);
            match std::fs::remove_file(&path) {
                Ok(()) => {}
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                Err(err) => {
                    return Err(DesktopRpcError::internal(format!(
                        "cannot remove {}: {err}",
                        path.display()
                    )));
                }
            }
        }
        let settings = lock_mutex(&self.state).settings.clone();
        let next_host = build_host(&self.data_dir, &settings, self.logs.clone())?;
        let mut inner = lock_mutex(&self.state);
        inner.host = next_host;
        inner.last_error = None;
        Ok(())
    }

    fn current_host(&self) -> NodeHost {
        lock_mutex(&self.state).host.clone()
    }

    pub fn status(&self) -> DesktopStatus {
        let (host, service_running, last_error, settings) = {
            let inner = lock_mutex(&self.state);
            (
                inner.host.clone(),
                inner.active.as_ref().is_some_and(ActiveRun::is_running),
                inner.last_error.clone(),
                inner.settings.clone(),
            )
        };
        let service_items = host.services().unwrap_or_default();
        DesktopStatus {
            service_running,
            last_error,
            settings,
            service_items,
            host: host.status(),
        }
    }

    pub async fn handle(&self, id: u64, request: DesktopRequest) -> RpcResponse {
        match self.dispatch(request).await {
            Ok(value) => RpcResponse {
                id,
                ok: true,
                result: Some(value),
                code: None,
                error: None,
            },
            Err(err) => RpcResponse::failure(id, err),
        }
    }

    async fn dispatch(
        &self,
        request: DesktopRequest,
    ) -> Result<serde_json::Value, DesktopRpcError> {
        let to_val = |v: serde_json::Value| Ok(v);
        match request {
            DesktopRequest::Status => serde_json::to_value(self.status())
                .map_err(|e| DesktopRpcError::internal(e.to_string())),
            DesktopRequest::GetSettings => {
                let settings = lock_mutex(&self.state).settings.clone();
                serde_json::to_value(settings).map_err(|e| DesktopRpcError::internal(e.to_string()))
            }
            DesktopRequest::Start => {
                self.start().await?;
                to_val(serde_json::json!({ "started": true }))
            }
            DesktopRequest::Stop => {
                self.stop().await;
                to_val(serde_json::json!({ "stopped": true }))
            }
            DesktopRequest::Reconfigure { settings, restart } => {
                let saved = self.reconfigure(settings, restart).await?;
                serde_json::to_value(saved).map_err(|e| DesktopRpcError::internal(e.to_string()))
            }
            DesktopRequest::NotifyNetworkChanged => {
                self.current_host().notify_network_changed();
                to_val(serde_json::json!({}))
            }
            DesktopRequest::FetchServerKey { control_url } => {
                let trimmed = control_url.trim().trim_end_matches('/');
                if !secure_or_loopback(trimmed) {
                    return Err(DesktopRpcError::invalid(
                        "control server URL must start with https:// (plain http:// only for localhost)",
                    ));
                }
                let client = ControlClient::new(trimmed)
                    .map_err(|err| DesktopRpcError::invalid(err.to_string()))?;
                let info = client
                    .info()
                    .await
                    .map_err(|err| DesktopRpcError::internal(format!("{err:#}")))?;
                to_val(serde_json::json!({ "serverKey": info.server_key.to_string() }))
            }
            DesktopRequest::StartEnrollCode => {
                self.current_host().start_code()?;
                to_val(serde_json::json!({}))
            }
            DesktopRequest::CancelEnrollCode => {
                self.current_host().cancel_code();
                to_val(serde_json::json!({}))
            }
            DesktopRequest::JoinWithKey { key } => {
                let account: AccountView = self.current_host().join_with_key(&key).await?;
                serde_json::to_value(account).map_err(|e| DesktopRpcError::internal(e.to_string()))
            }
            DesktopRequest::ResetAccount => {
                self.reset_account().await?;
                to_val(serde_json::json!({}))
            }
            DesktopRequest::ListServices => {
                let list: Vec<ListedService> = self.current_host().services()?;
                serde_json::to_value(list).map_err(|e| DesktopRpcError::internal(e.to_string()))
            }
            DesktopRequest::AddService {
                name,
                target,
                kind,
                id,
            } => {
                let created: ManagedService = self.current_host().add_service(NewService {
                    name,
                    target,
                    kind: kind.filter(|s| !s.trim().is_empty()),
                    id: id.filter(|s| !s.trim().is_empty()),
                })?;
                serde_json::to_value(created).map_err(|e| DesktopRpcError::internal(e.to_string()))
            }
            DesktopRequest::UpdateService {
                id_or_name,
                name,
                target,
                kind,
            } => {
                let updated: ManagedService = self.current_host().update_service(
                    &id_or_name,
                    ServicePatch {
                        name: name.filter(|s| !s.trim().is_empty()),
                        target: target.filter(|s| !s.trim().is_empty()),
                        kind: kind.filter(|s| !s.trim().is_empty()),
                    },
                )?;
                serde_json::to_value(updated).map_err(|e| DesktopRpcError::internal(e.to_string()))
            }
            DesktopRequest::RemoveService { id_or_name } => {
                let removed: ManagedService = self.current_host().remove_service(&id_or_name)?;
                serde_json::to_value(removed).map_err(|e| DesktopRpcError::internal(e.to_string()))
            }
            DesktopRequest::ProbeLocal => {
                let existing: Vec<String> = self
                    .current_host()
                    .services()?
                    .into_iter()
                    .map(|item| item.target)
                    .collect();
                let mut found: Vec<Found> = probe::probe().await;
                found.retain(|item| !existing.contains(&item.target));
                serde_json::to_value(found).map_err(|e| DesktopRpcError::internal(e.to_string()))
            }
            DesktopRequest::ProbeHost { host } => {
                let existing: Vec<String> = self
                    .current_host()
                    .services()?
                    .into_iter()
                    .map(|item| item.target)
                    .collect();
                let mut found: Vec<Found> = probe::probe_host(&host)
                    .await
                    .map_err(DesktopRpcError::invalid)?;
                found.retain(|item| !existing.contains(&item.target));
                serde_json::to_value(found).map_err(|e| DesktopRpcError::internal(e.to_string()))
            }
            DesktopRequest::LockStatus => {
                let lock: LockView = self.current_host().lock_view();
                serde_json::to_value(lock).map_err(|e| DesktopRpcError::internal(e.to_string()))
            }
            DesktopRequest::SetLockKeys { keys } => {
                let joined = keys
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
                    return Err(DesktopRpcError::invalid(
                        "enter at least one 64-hex lock public key",
                    ));
                }
                let parsed =
                    parse_keys(&joined).map_err(|err| DesktopRpcError::invalid(err.to_string()))?;
                let view = self.current_host().set_lock_keys(parsed)?;
                serde_json::to_value(view).map_err(|e| DesktopRpcError::internal(e.to_string()))
            }
            DesktopRequest::ResetLock => {
                let view = self.current_host().reset_lock()?;
                serde_json::to_value(view).map_err(|e| DesktopRpcError::internal(e.to_string()))
            }
            DesktopRequest::LogsSince { after, limit } => {
                let lines: Vec<LogLine> = self.logs.since(after, limit.min(logs::TAIL_LINES));
                serde_json::to_value(lines).map_err(|e| DesktopRpcError::internal(e.to_string()))
            }
            DesktopRequest::CheckUpdate => {
                let view = self.current_host().check_update().await?;
                serde_json::to_value(view).map_err(|e| DesktopRpcError::internal(e.to_string()))
            }
            DesktopRequest::ApplyUpdate => {
                let view = self.current_host().apply_update().await?;
                serde_json::to_value(view).map_err(|e| DesktopRpcError::internal(e.to_string()))
            }
            DesktopRequest::Quit => {
                self.stop().await;
                self.quit.cancel();
                to_val(serde_json::json!({ "quit": true }))
            }
        }
    }
}

fn write_json_line<W: std::io::Write>(
    writer: &Arc<Mutex<W>>,
    response: &RpcResponse,
) -> std::io::Result<()> {
    let mut line = serde_json::to_vec(response)
        .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err))?;
    line.push(b'\n');
    let mut out = lock_mutex(writer);
    out.write_all(&line)?;
    out.flush()
}

/// Runs the JSON-line loop over `reader` and `writer` until EOF or `quit`.
pub async fn serve_lines<R, W>(
    controller: DesktopController,
    mut reader: R,
    writer: Arc<Mutex<W>>,
) -> anyhow::Result<()>
where
    R: AsyncBufRead + Unpin,
    W: std::io::Write + Send + 'static,
{
    let auto_start = lock_mutex(&controller.state).settings.auto_start_node;
    if auto_start && let Err(err) = controller.start().await {
        lock_mutex(&controller.state).last_error = Some(err.message);
    }

    let mut line = String::new();
    let mut tasks = Vec::new();
    loop {
        line.clear();
        let read = tokio::select! {
            () = controller.quit.cancelled() => break,
            res = reader.read_line(&mut line) => res?,
        };
        if read == 0 {
            break;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        match serde_json::from_str::<RpcEnvelope>(trimmed) {
            Ok(envelope) if envelope.request.runs_in_background() => {
                let ctl = controller.clone();
                let out = Arc::clone(&writer);
                tasks.push(tokio::spawn(async move {
                    let reply = ctl.handle(envelope.id, envelope.request).await;
                    let _ = write_json_line(&out, &reply);
                }));
                tasks.retain(|handle| !handle.is_finished());
            }
            Ok(envelope) => {
                let reply = controller.handle(envelope.id, envelope.request).await;
                write_json_line(&writer, &reply)?;
            }
            Err(err) => {
                let id = serde_json::from_str::<serde_json::Value>(trimmed)
                    .ok()
                    .and_then(|v| v.get("id")?.as_u64())
                    .unwrap_or(0);
                let reply =
                    RpcResponse::failure(id, DesktopRpcError::invalid(format!("bad json: {err}")));
                write_json_line(&writer, &reply)?;
            }
        }
    }
    for handle in tasks {
        let _ = tokio::time::timeout(Duration::from_secs(2), handle).await;
    }
    controller.stop().await;
    Ok(())
}

/// Entrypoint for `palveni-node desktop-stdio --data-dir <PATH>`.
pub async fn run_stdio(data_dir: PathBuf) -> anyhow::Result<()> {
    std::fs::create_dir_all(&data_dir)
        .with_context(|| format!("cannot create {}", data_dir.display()))?;
    let logs = logs::init_shared(Some(&data_dir.join("node.log")));
    let controller = DesktopController::new(data_dir, logs)?;
    let reader = BufReader::new(tokio::io::stdin());
    let writer = Arc::new(Mutex::new(std::io::BufWriter::new(std::io::stdout())));
    serve_lines(controller, reader, writer).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn short_tempdir() -> tempfile::TempDir {
        let mut builder = tempfile::Builder::new();
        builder.prefix("pnd");
        #[cfg(unix)]
        {
            builder.tempdir_in("/tmp").unwrap()
        }
        #[cfg(not(unix))]
        {
            builder.tempdir().unwrap()
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn desktop_stdio_manages_lifecycle_services_and_settings() {
        let dir = short_tempdir();
        let data_dir = dir.path().join("data");
        std::fs::create_dir_all(&data_dir).unwrap();
        let initial = DesktopSettings {
            control_url: "http://127.0.0.1:19999".to_owned(),
            server_key: None,
            name: Some("DeskPC".to_owned()),
            port: 0,
            bind_ips: Vec::new(),
            auto_start_node: false,
            auto_update: false,
        };
        initial.save(&data_dir).unwrap();

        let controller = DesktopController::new(data_dir.clone(), LogTail::default()).unwrap();
        let input = concat!(
            r#"{"id":1,"cmd":"status"}"#,
            "\n",
            r#"{"id":2,"cmd":"add_service","name":"Emby","target":"127.0.0.1:8096","kind":"http"}"#,
            "\n",
            r#"{"id":3,"cmd":"start"}"#,
            "\n",
            r#"{"id":4,"cmd":"status"}"#,
            "\n",
            r#"{"id":5,"cmd":"quit"}"#,
            "\n"
        );
        let output: Arc<Mutex<Vec<u8>>> = Arc::new(Mutex::new(Vec::new()));
        serve_lines(
            controller,
            BufReader::new(input.as_bytes()),
            Arc::clone(&output),
        )
        .await
        .unwrap();

        let raw = String::from_utf8(lock_mutex(&output).clone()).unwrap();
        let mut replies: Vec<serde_json::Value> = raw
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        replies.sort_by_key(|v| v["id"].as_u64().unwrap());
        assert_eq!(replies.len(), 5);
        assert!(
            replies.iter().all(|v| v["ok"].as_bool() == Some(true)),
            "{raw}"
        );
        assert_eq!(replies[0]["result"]["name"], "DeskPC");
        assert_eq!(replies[0]["result"]["serviceRunning"], false);
        assert_eq!(replies[1]["result"]["id"], "emby");
        assert_eq!(replies[3]["result"]["serviceRunning"], true);
        assert_eq!(
            replies[3]["result"]["serviceItems"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
    }
}
