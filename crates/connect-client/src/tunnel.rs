//! Tunnels from this device to home nodes.
//!
//! The app keeps one [`Connector`] (one QUIC endpoint, keyed by the device
//! identity) and opens a [`Tunnel`] per node. Services are then reached
//! either as raw streams ([`Tunnel::open_stream`]) or, for existing network
//! code, through a loopback port ([`Tunnel::forward`]): a media library at
//! `http://127.0.0.1:<port>` behaves as if it were on the local network.

use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, PoisonError, RwLock};
use std::time::Duration;

use iroh::endpoint::{Connection, RecvStream, SendStream, VarInt, presets};
use iroh::{Endpoint, EndpointAddr, EndpointId, RelayMode, RelayUrl, SecretKey};
use palveni_connect_proto::api::{GrantReply, GrantRequest, NodeDial, RelayDirectory};
use palveni_connect_proto::time::unix_now;
use palveni_connect_proto::wire::{self, ClientFrame, NodeFrame, close};
use palveni_connect_proto::{SecretIdentity, ServiceScope};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;
use tokio::time::{sleep, timeout};
use tokio_util::sync::CancellationToken;
use tracing::{debug, warn};

use crate::control::ControlApi;
use crate::error::ClientError;

/// Per dial attempt; a failed first attempt is retried once with fresh
/// addresses from a new grant (the node may have just moved).
const CONNECT_TIMEOUT: Duration = Duration::from_secs(12);
const HELLO_TIMEOUT: Duration = Duration::from_secs(15);
/// The node may wait for a direct path and then for the service to answer.
const OPEN_TIMEOUT: Duration = Duration::from_secs(20);
const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Debug, Clone, Default)]
pub struct ConnectorOptions {
    /// Never use direct paths (for tests of the relay rules).
    pub relay_only: bool,
}

/// This device's endpoint plus its control-server session.
#[derive(Debug, Clone)]
pub struct Connector {
    endpoint: Endpoint,
    api: ControlApi,
    device_id: String,
    certificates: Arc<RwLock<Vec<String>>>,
    /// One shared tunnel per node, for [`Connector::tunnel`].
    shared: Arc<tokio::sync::Mutex<std::collections::HashMap<String, Tunnel>>>,
}

impl Connector {
    /// Opens the device's endpoint. It homes on the nearest signal relay;
    /// the data relay of a node is used only while dialing that node.
    pub async fn bind(
        identity: &SecretIdentity,
        api: ControlApi,
        device_id: &str,
        relays: &RelayDirectory,
        options: ConnectorOptions,
    ) -> Result<Self, ClientError> {
        let urls = if relays.signal.is_empty() {
            &relays.data
        } else {
            &relays.signal
        };
        let urls: Vec<RelayUrl> = urls
            .iter()
            .filter_map(|relay| relay.url.parse().ok())
            .collect();
        let mut builder = Endpoint::builder(presets::Minimal)
            .secret_key(SecretKey::from_bytes(&identity.secret_bytes()))
            .relay_mode(if urls.is_empty() {
                RelayMode::Disabled
            } else {
                RelayMode::custom(urls)
            });
        if options.relay_only {
            builder = builder.clear_ip_transports();
        }
        let endpoint = builder.bind().await.map_err(ClientError::transport)?;
        Ok(Self {
            endpoint,
            api,
            device_id: device_id.to_owned(),
            certificates: Arc::new(RwLock::new(Vec::new())),
            shared: Arc::default(),
        })
    }

    /// The live shared tunnel to a node, opening one (with every service the
    /// account may use) when there is none or the last one closed. Several
    /// services of one node share it, so a device holds one tunnel per node.
    pub async fn tunnel(&self, node_id: &str) -> Result<Tunnel, ClientError> {
        let mut shared = self.shared.lock().await;
        if let Some(tunnel) = shared.get(node_id)
            && !tunnel.is_closed()
        {
            return Ok(tunnel.clone());
        }
        let tunnel = self.open(node_id, None).await?;
        shared.insert(node_id.to_owned(), tunnel.clone());
        Ok(tunnel)
    }

    /// Forgets a node's shared tunnel (after it failed), closing it.
    pub async fn drop_tunnel(&self, node_id: &str) {
        if let Some(tunnel) = self.shared.lock().await.remove(node_id) {
            tunnel.close();
        }
    }

    /// A loopback port for one service of a node that keeps working across
    /// tunnel losses; see [`ServiceEndpoint`].
    pub async fn serve(
        &self,
        node_id: &str,
        service: &str,
        bind: SocketAddr,
    ) -> Result<ServiceEndpoint, ClientError> {
        ServiceEndpoint::start(self.clone(), node_id, service, bind).await
    }

    /// Device certificates from node owners (for locked nodes), presented
    /// with every new tunnel. See `palveni_connect_proto::cert`.
    pub fn set_certificates(&self, certificates: Vec<String>) {
        *self
            .certificates
            .write()
            .unwrap_or_else(PoisonError::into_inner) = certificates;
    }

    pub fn endpoint(&self) -> &Endpoint {
        &self.endpoint
    }

    pub fn api(&self) -> &ControlApi {
        &self.api
    }

    /// Asks the control server for a grant and opens a tunnel to the node.
    /// `services` narrows the grant; `None` asks for everything allowed.
    pub async fn open(
        &self,
        node_id: &str,
        services: Option<ServiceScope>,
    ) -> Result<Tunnel, ClientError> {
        let request = GrantRequest {
            device_id: self.device_id.clone(),
            services: services.clone(),
        };
        let mut reply = self.api.grant(node_id, &request).await?;
        let connection = match self.dial(&reply.node).await {
            Ok(connection) => connection,
            Err(first) => {
                debug!(node = node_id, error = %first, "dial failed, retrying with fresh addresses");
                reply = self.api.grant(node_id, &request).await?;
                self.dial(&reply.node).await?
            }
        };
        let (mut send, mut recv) = connection
            .open_bi()
            .await
            .map_err(|error| ClientError::Closed(error.to_string()))?;
        let hello = ClientFrame::Hello {
            grant: reply.grant.clone(),
            version: VERSION.to_owned(),
            certificates: self
                .certificates
                .read()
                .unwrap_or_else(PoisonError::into_inner)
                .clone(),
        };
        wire::write_frame(&mut send, &hello)
            .await
            .map_err(|error| closed_reason(&connection, &error.to_string()))?;
        let answer = timeout(HELLO_TIMEOUT, wire::read_frame::<_, NodeFrame>(&mut recv))
            .await
            .map_err(|_| ClientError::Timeout("the node did not answer"))?
            .map_err(|error| closed_reason(&connection, &error.to_string()))?;
        let (expires_at, node_time) = match answer {
            NodeFrame::Welcome {
                expires_at,
                node_time,
            } => (expires_at, node_time),
            NodeFrame::Refused { code, message } => {
                return Err(ClientError::Refused { code, message });
            }
            other => {
                return Err(ClientError::Invalid(format!(
                    "unexpected answer from the node: {other:?}"
                )));
            }
        };
        let shared = Arc::new(TunnelShared {
            connection,
            node_id: node_id.to_owned(),
            expires_at: AtomicU64::new(expires_at),
            clock_offset: AtomicI64::new(
                i64::try_from(i128::from(node_time) - i128::from(unix_now())).unwrap_or(0),
            ),
            relay: AtomicBool::new(reply.relay),
            cancel: CancellationToken::new(),
        });
        let renewal = tokio::spawn(renew(shared.clone(), self.api.clone(), request, send, recv));
        Ok(Tunnel {
            shared,
            _renewal: Arc::new(AbortOnDrop(renewal)),
        })
    }

    async fn dial(&self, node: &NodeDial) -> Result<Connection, ClientError> {
        let id = EndpointId::from_bytes(node.endpoint_id.as_bytes())
            .map_err(|error| ClientError::Invalid(error.to_string()))?;
        let mut addr = EndpointAddr::new(id);
        if let Some(url) = node.relay_url.as_deref().and_then(|url| url.parse().ok()) {
            addr = addr.with_relay_url(url);
        }
        for direct in &node.direct_addrs {
            if let Ok(direct) = direct.parse::<SocketAddr>() {
                addr = addr.with_ip_addr(direct);
            }
        }
        timeout(CONNECT_TIMEOUT, self.endpoint.connect(addr, wire::ALPN))
            .await
            .map_err(|_| ClientError::Timeout("cannot reach the node"))?
            .map_err(ClientError::transport)
    }

    /// Closes every shared tunnel but keeps the endpoint: service endpoints
    /// open new tunnels on their next connection.
    pub async fn close_tunnels(&self) {
        for (_, tunnel) in self.shared.lock().await.drain() {
            tunnel.close();
        }
    }

    /// Tells the transport the network changed (Wi-Fi to cellular, back from
    /// the background), so it re-checks paths now instead of after a timeout.
    pub async fn network_changed(&self) {
        self.endpoint.network_change().await;
    }

    /// Closes the tunnels and the endpoint; nothing served by this connector
    /// works afterwards.
    pub async fn close(&self) {
        self.close_tunnels().await;
        self.endpoint.close().await;
    }
}

fn closed_reason(connection: &Connection, fallback: &str) -> ClientError {
    match connection.close_reason() {
        Some(reason) => ClientError::Closed(reason.to_string()),
        None => ClientError::Closed(fallback.to_owned()),
    }
}

struct AbortOnDrop(JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

struct TunnelShared {
    connection: Connection,
    node_id: String,
    /// Grant expiry in the node's (= control server's) clock.
    expires_at: AtomicU64,
    clock_offset: AtomicI64,
    relay: AtomicBool,
    cancel: CancellationToken,
}

impl TunnelShared {
    fn node_now(&self) -> u64 {
        unix_now()
            .checked_add_signed(self.clock_offset.load(Ordering::Relaxed))
            .unwrap_or(0)
    }
}

/// How the tunnel's packets currently travel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PathKind {
    /// Straight between this device and the node (after hole punching or on
    /// the same network).
    Direct,
    /// Forwarded by a relay.
    Relay,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PathInfo {
    pub kind: PathKind,
    pub rtt: Option<Duration>,
    /// `ip:1.2.3.4:5678` or `relay:https://…`.
    pub remote: Option<String>,
}

/// An open tunnel. Cheap to clone; the tunnel closes when the last clone is
/// dropped or [`Tunnel::close`] is called.
#[derive(Clone)]
pub struct Tunnel {
    shared: Arc<TunnelShared>,
    _renewal: Arc<AbortOnDrop>,
}

impl std::fmt::Debug for Tunnel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Tunnel")
            .field("node_id", &self.shared.node_id)
            .field("path", &self.path())
            .finish_non_exhaustive()
    }
}

impl Tunnel {
    pub fn node_id(&self) -> &str {
        &self.shared.node_id
    }

    /// Whether the node's owner lets this tunnel carry data over a relay.
    /// When false, streams work only once a direct path exists.
    pub fn relay_allowed(&self) -> bool {
        self.shared.relay.load(Ordering::Relaxed)
    }

    pub fn expires_at(&self) -> u64 {
        self.shared.expires_at.load(Ordering::Relaxed)
    }

    pub fn path(&self) -> PathInfo {
        let paths = self.shared.connection.paths();
        let selected = paths.iter().find(|path| path.is_selected());
        match selected {
            Some(path) => PathInfo {
                kind: if path.is_ip() {
                    PathKind::Direct
                } else if path.is_relay() {
                    PathKind::Relay
                } else {
                    PathKind::Unknown
                },
                rtt: Some(path.rtt()),
                remote: Some(path.remote_addr().to_string()),
            },
            None => PathInfo {
                kind: PathKind::Unknown,
                rtt: None,
                remote: None,
            },
        }
    }

    /// Opens a stream to one service of the node.
    pub async fn open_stream(
        &self,
        service: &str,
    ) -> Result<(SendStream, RecvStream), ClientError> {
        let connection = &self.shared.connection;
        let (mut send, mut recv) = connection
            .open_bi()
            .await
            .map_err(|error| closed_reason(connection, &error.to_string()))?;
        let open = ClientFrame::Open {
            service: service.to_owned(),
        };
        wire::write_frame(&mut send, &open)
            .await
            .map_err(|error| closed_reason(connection, &error.to_string()))?;
        let answer = timeout(OPEN_TIMEOUT, wire::read_frame::<_, NodeFrame>(&mut recv))
            .await
            .map_err(|_| ClientError::Timeout("the node did not open the stream"))?
            .map_err(|error| closed_reason(connection, &error.to_string()))?;
        match answer {
            NodeFrame::Opened => Ok((send, recv)),
            NodeFrame::Refused { code, message } => Err(ClientError::Refused { code, message }),
            other => Err(ClientError::Invalid(format!(
                "unexpected answer from the node: {other:?}"
            ))),
        }
    }

    /// Listens on `bind` (use `127.0.0.1:0`) and carries every accepted TCP
    /// connection to `service`.
    pub async fn forward(&self, service: &str, bind: SocketAddr) -> Result<Forward, ClientError> {
        let listener = TcpListener::bind(bind)
            .await
            .map_err(ClientError::transport)?;
        let local_addr = listener.local_addr().map_err(ClientError::transport)?;
        let cancel = self.shared.cancel.child_token();
        let (tunnel, service, stop) = (self.clone(), service.to_owned(), cancel.clone());
        let task = tokio::spawn(async move {
            loop {
                let accepted = tokio::select! {
                    () = stop.cancelled() => break,
                    accepted = listener.accept() => accepted,
                };
                let Ok((mut tcp, peer)) = accepted else {
                    continue;
                };
                let _ = tcp.set_nodelay(true);
                let (tunnel, service) = (tunnel.clone(), service.clone());
                tokio::spawn(async move {
                    match tunnel.open_stream(&service).await {
                        Ok((send, recv)) => {
                            let mut quic = tokio::io::join(recv, send);
                            if let Err(error) =
                                tokio::io::copy_bidirectional(&mut tcp, &mut quic).await
                            {
                                debug!(%peer, %error, "forwarded connection ended");
                            }
                        }
                        Err(error) => warn!(%service, %error, "cannot open a stream"),
                    }
                });
            }
        });
        Ok(Forward {
            local_addr,
            cancel,
            _task: Arc::new(AbortOnDrop(task)),
        })
    }

    /// Resolves when the tunnel closes, with the reason.
    pub async fn closed(&self) -> String {
        self.shared.connection.closed().await.to_string()
    }

    pub fn is_closed(&self) -> bool {
        self.shared.connection.close_reason().is_some()
    }

    pub fn close(&self) {
        self.shared.cancel.cancel();
        self.shared
            .connection
            .close(VarInt::from_u32(close::NORMAL), b"closed by the app");
    }
}

/// A loopback listener that forwards into a tunnel; stops when dropped.
#[derive(Clone)]
pub struct Forward {
    local_addr: SocketAddr,
    cancel: CancellationToken,
    _task: Arc<AbortOnDrop>,
}

impl Forward {
    pub fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    pub fn stop(&self) {
        self.cancel.cancel();
    }
}

/// Keeps the grant fresh: asks the control server for a new one well before
/// the current one expires and hands it to the node.
async fn renew(
    shared: Arc<TunnelShared>,
    api: ControlApi,
    request: GrantRequest,
    mut send: SendStream,
    mut recv: RecvStream,
) {
    loop {
        let remaining = shared
            .expires_at
            .load(Ordering::Relaxed)
            .saturating_sub(shared.node_now());
        let margin = (remaining / 3).clamp(10, 120);
        tokio::select! {
            () = shared.cancel.cancelled() => return,
            () = sleep(Duration::from_secs(remaining.saturating_sub(margin))) => {}
        }
        let reply: GrantReply = match api.grant(&shared.node_id, &request).await {
            Ok(reply) => reply,
            Err(error) => {
                warn!(node = %shared.node_id, %error, "cannot renew the grant");
                if !error.is_transient() {
                    // Access ended (unshared, signed out…); the node closes the
                    // tunnel when the current grant runs out.
                    return;
                }
                sleep(Duration::from_secs(15)).await;
                continue;
            }
        };
        shared.relay.store(reply.relay, Ordering::Relaxed);
        let frame = ClientFrame::Renew { grant: reply.grant };
        if wire::write_frame(&mut send, &frame).await.is_err() {
            return;
        }
        match wire::read_frame::<_, NodeFrame>(&mut recv).await {
            Ok(NodeFrame::Renewed { expires_at }) => {
                shared.expires_at.store(expires_at, Ordering::Relaxed);
            }
            Ok(NodeFrame::Refused { code, message }) => {
                warn!(node = %shared.node_id, ?code, %message, "the node refused the renewed grant");
                sleep(Duration::from_secs(15)).await;
            }
            Ok(_) | Err(_) => return,
        }
    }
}

/// A loopback port for one service of a node, for apps.
///
/// The port stays the same for the endpoint's lifetime, so the app can keep
/// using `http://127.0.0.1:<port>` as the source's address. Every accepted
/// connection goes through the node's current shared tunnel; when that tunnel
/// has closed (the app was suspended, the network changed, the grant could not
/// be renewed) the next connection opens a new one. Nothing is opened until
/// the first connection arrives, unless [`ServiceEndpoint::warm_up`] is called.
#[derive(Clone)]
pub struct ServiceEndpoint {
    local_addr: SocketAddr,
    state: Arc<EndpointState>,
    _task: Arc<AbortOnDrop>,
}

struct EndpointState {
    connector: Connector,
    node_id: String,
    service: String,
    last_error: std::sync::Mutex<Option<String>>,
    stop: CancellationToken,
}

impl EndpointState {
    fn remember(&self, error: &ClientError) {
        *self
            .last_error
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(error.to_string());
    }

    /// Opens a stream, retrying once on a fresh tunnel if the shared one died.
    async fn open_stream(&self) -> Result<(SendStream, RecvStream), ClientError> {
        let tunnel = self.connector.tunnel(&self.node_id).await?;
        match tunnel.open_stream(&self.service).await {
            Ok(stream) => Ok(stream),
            Err(ClientError::Closed(_) | ClientError::Timeout(_)) => {
                self.connector.drop_tunnel(&self.node_id).await;
                let tunnel = self.connector.tunnel(&self.node_id).await?;
                tunnel.open_stream(&self.service).await
            }
            Err(error) => Err(error),
        }
    }
}

impl std::fmt::Debug for ServiceEndpoint {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ServiceEndpoint")
            .field("local_addr", &self.local_addr)
            .field("node_id", &self.state.node_id)
            .field("service", &self.state.service)
            .finish_non_exhaustive()
    }
}

impl ServiceEndpoint {
    async fn start(
        connector: Connector,
        node_id: &str,
        service: &str,
        bind: SocketAddr,
    ) -> Result<Self, ClientError> {
        let listener = TcpListener::bind(bind).await.map_err(|error| {
            if error.kind() == std::io::ErrorKind::AddrInUse {
                ClientError::PortInUse(bind.port())
            } else {
                ClientError::transport(error)
            }
        })?;
        let local_addr = listener.local_addr().map_err(ClientError::transport)?;
        let state = Arc::new(EndpointState {
            connector,
            node_id: node_id.to_owned(),
            service: service.to_owned(),
            last_error: std::sync::Mutex::new(None),
            stop: CancellationToken::new(),
        });
        let task_state = state.clone();
        let task = tokio::spawn(async move {
            loop {
                let accepted = tokio::select! {
                    () = task_state.stop.cancelled() => break,
                    accepted = listener.accept() => accepted,
                };
                let Ok((mut tcp, _)) = accepted else {
                    continue;
                };
                let _ = tcp.set_nodelay(true);
                let state = task_state.clone();
                tokio::spawn(async move {
                    match state.open_stream().await {
                        Ok((send, recv)) => {
                            let mut quic = tokio::io::join(recv, send);
                            let _ = tokio::io::copy_bidirectional(&mut tcp, &mut quic).await;
                        }
                        Err(error) => {
                            warn!(node = %state.node_id, service = %state.service, %error, "cannot reach the service");
                            state.remember(&error);
                        }
                    }
                });
            }
        });
        Ok(Self {
            local_addr,
            state,
            _task: Arc::new(AbortOnDrop(task)),
        })
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    pub fn node_id(&self) -> &str {
        &self.state.node_id
    }

    pub fn service(&self) -> &str {
        &self.state.service
    }

    /// Opens (or reuses) the tunnel now and checks the service answers,
    /// instead of waiting for the first connection.
    pub async fn warm_up(&self) -> Result<(), ClientError> {
        let result = self.state.open_stream().await.map(drop);
        if let Err(error) = &result {
            self.state.remember(error);
        }
        result
    }

    /// The current tunnel's path, if a tunnel is open.
    pub async fn path(&self) -> Option<PathInfo> {
        let shared = self.state.connector.shared.lock().await;
        shared
            .get(&self.state.node_id)
            .filter(|tunnel| !tunnel.is_closed())
            .map(Tunnel::path)
    }

    /// Whether the open tunnel may carry data over a relay.
    pub async fn relay_allowed(&self) -> Option<bool> {
        let shared = self.state.connector.shared.lock().await;
        shared
            .get(&self.state.node_id)
            .filter(|tunnel| !tunnel.is_closed())
            .map(Tunnel::relay_allowed)
    }

    /// The last error a connection through this endpoint ran into.
    pub fn last_error(&self) -> Option<String> {
        self.state
            .last_error
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Stops listening; connections in flight finish.
    pub fn stop(&self) {
        self.state.stop.cancel();
    }
}
