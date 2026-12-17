//! Tunnels from this device to home nodes.
//!
//! The app keeps one [`Connector`] (one QUIC endpoint, keyed by the device
//! identity) and opens a [`Tunnel`] per node. Services are then reached
//! either as raw streams ([`Tunnel::open_stream`]) or, for existing network
//! code, through a loopback port ([`Tunnel::forward`]): a media library at
//! `http://127.0.0.1:<port>` behaves as if it were on the local network.
//!
//! Nothing stays busy while the app does not use a node: a shared tunnel
//! with no stream open for a while is closed, and once no tunnel is left the
//! endpoint itself (its relay connection and path probing) is closed too.
//! Both come back on the next connection (see [`IdleLimits`]).

use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError, RwLock, Weak};
use std::time::{Duration, Instant};

use iroh::endpoint::{Connection, RecvStream, SendStream, VarInt, presets};
use iroh::{Endpoint, EndpointAddr, EndpointId, RelayMode, RelayUrl, SecretKey, TransportAddr};
use palveni_connect_proto::api::{GrantReply, GrantRequest, NodeDial, RelayDirectory};
use palveni_connect_proto::time::unix_now;
use palveni_connect_proto::wire::{self, ClientFrame, NodeFrame, RefusalCode, close};
use palveni_connect_proto::{EndpointKey, SecretIdentity, ServiceScope};
use tokio::io::{AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpSocket, TcpStream};
use tokio::task::JoinHandle;
use tokio::time::{sleep, timeout};
use tokio_util::sync::CancellationToken;
use tracing::{debug, warn};

use crate::control::ControlApi;
use crate::error::ClientError;
use crate::lock::NodeLock;

/// Per dial attempt; a failed first attempt is retried once with fresh
/// addresses from a new grant (the node may have just moved).
const CONNECT_TIMEOUT: Duration = Duration::from_secs(12);
const PRIMARY_HEAD_START: Duration = Duration::from_secs(4);
const HELLO_TIMEOUT: Duration = Duration::from_secs(15);
/// Grant attempts, a second apart, while a node has not published a relay.
const UNPUBLISHED_NODE_RETRIES: usize = 5;
/// The node may wait for a direct path and then for the service to answer.
const OPEN_TIMEOUT: Duration = Duration::from_secs(20);
/// How long after opening a tunnel a stream refused for lack of a direct
/// path is tried again once one appears (see [`Tunnel::open_stream`]).
const DIRECT_SETTLE: Duration = Duration::from_secs(15);
const MAX_CONCURRENT_BIDI_STREAMS: u32 = 64;
const STREAM_RECEIVE_WINDOW_BYTES: u32 = 8 << 20;
const CONNECTION_RECEIVE_WINDOW_BYTES: u32 = 32 << 20;
const CONNECTION_SEND_WINDOW_BYTES: u64 = 16 << 20;
/// Sized to match 64 KiB UDP GSO send batches so one poll fills a batch.
const STREAM_COPY_BUFFER_BYTES: usize = 64 * 1024;
/// Initial local TCP request bytes eligible to travel alongside `Open` so a
/// client-speaks-first protocol saves one full tunnel RTT per new connection.
const PREFETCH_MAX_BYTES: usize = 64 * 1024;
const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Debug, Clone, Default)]
pub struct ConnectorOptions {
    /// Never use direct paths (for tests of the relay rules).
    pub relay_only: bool,
    pub idle: IdleLimits,
    /// Optional explicit DNS servers (used on Android where `/etc/resolv.conf`
    /// is absent and system nameservers come from `ConnectivityManager`).
    pub dns_servers: Vec<std::net::IpAddr>,
}

/// When idle parts of a [`Connector`] are closed. They reopen on demand, at
/// the cost of a new grant and handshake (about a second) on the next
/// connection.
#[derive(Debug, Clone, Copy)]
pub struct IdleLimits {
    /// A shared tunnel ([`Connector::tunnel`]) with no stream open for this
    /// long is closed. A tunnel that cannot carry data (no direct path and
    /// no relay allowance) has no streams, so it does not linger either.
    pub tunnel: Duration,
    /// With no tunnel open for this long, the endpoint is closed: no relay
    /// connection, no path probing, no keep-alives.
    pub endpoint: Duration,
    /// How often the connector looks.
    pub check: Duration,
}

impl Default for IdleLimits {
    fn default() -> Self {
        Self {
            tunnel: Duration::from_secs(180),
            endpoint: Duration::from_secs(60),
            check: Duration::from_secs(10),
        }
    }
}

/// This device's endpoint plus its control-server session.
#[derive(Debug, Clone)]
pub struct Connector {
    transport: Arc<Transport>,
    api: ControlApi,
    device_id: String,
    certificates: Arc<RwLock<Vec<String>>>,
    /// One shared tunnel per node, for [`Connector::tunnel`].
    shared: Arc<tokio::sync::Mutex<std::collections::HashMap<String, Tunnel>>>,
    /// Every tunnel opened here, shared or not, to tell whether the endpoint
    /// is still in use.
    tunnels: Arc<Mutex<Vec<Weak<TunnelShared>>>>,
    /// Loopback service endpoints served here, re-checked on network/wake transitions.
    endpoints: Arc<Mutex<Vec<Weak<EndpointState>>>>,
    relay_only: bool,
    // Only a hint; both addresses must still be present in a fresh grant.
    recent_backup: Arc<Mutex<Option<RelayHint>>>,
    _idle: Arc<AbortOnDrop>,
}

#[derive(Debug)]
struct RelayHint {
    node: EndpointKey,
    url: String,
    since: Instant,
}

impl RelayHint {
    fn applies(&self, node: &NodeDial) -> bool {
        self.node == node.endpoint_id
            && node.backup_relay_url.as_ref() == Some(&self.url)
            && self.since.elapsed() < Duration::from_secs(300)
    }
}

/// The QUIC endpoint, bound on demand and closed while idle. The device
/// key stays the same, so the node sees the same device either way.
struct Transport {
    secret: SecretKey,
    relays: Vec<RelayUrl>,
    relay_only: bool,
    dns_servers: RwLock<Vec<std::net::IpAddr>>,
    bound_physical_v4: Mutex<Option<Vec<std::net::Ipv4Addr>>>,
    endpoint: tokio::sync::Mutex<Option<Endpoint>>,
    /// The last time a tunnel was open or being opened.
    last_used: Mutex<Instant>,
    /// Tunnels being opened right now.
    opening: AtomicUsize,
    /// [`Connector::close`] was called: never bind again.
    closed: AtomicBool,
}

impl std::fmt::Debug for Transport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Transport")
            .field("relays", &self.relays)
            .field("closed", &self.closed.load(Ordering::Relaxed))
            .finish_non_exhaustive()
    }
}

impl Transport {
    /// The live endpoint, binding a new one if it was closed while idle.
    async fn endpoint(&self) -> Result<Endpoint, ClientError> {
        let mut slot = self.endpoint.lock().await;
        if self.closed.load(Ordering::Relaxed) {
            return Err(ClientError::Closed("the connector was closed".into()));
        }
        if let Some(endpoint) = slot.as_ref()
            && !endpoint.is_closed()
        {
            return Ok(endpoint.clone());
        }
        let make_base_builder = |dns: &[std::net::IpAddr]| {
            let mut b = Endpoint::builder(presets::Minimal)
                .secret_key(self.secret.clone())
                .transport_config(
                    iroh::endpoint::QuicTransportConfig::builder()
                        .max_concurrent_uni_streams(VarInt::from_u32(0))
                        .max_concurrent_bidi_streams(VarInt::from_u32(MAX_CONCURRENT_BIDI_STREAMS))
                        .stream_receive_window(VarInt::from_u32(STREAM_RECEIVE_WINDOW_BYTES))
                        .receive_window(VarInt::from_u32(CONNECTION_RECEIVE_WINDOW_BYTES))
                        .send_window(CONNECTION_SEND_WINDOW_BYTES)
                        .build(),
                )
                .relay_mode(if self.relays.is_empty() {
                    RelayMode::Disabled
                } else {
                    RelayMode::custom(self.relays.clone())
                });
            if self.relay_only {
                b = b.clear_ip_transports();
            }
            if !dns.is_empty() {
                let mut dns_builder = iroh::dns::DnsResolver::builder();
                for &ip in dns {
                    dns_builder =
                        dns_builder.add_nameserver_config(iroh::dns::NameserverConfig::udp(ip));
                }
                b = b.dns_resolver(dns_builder.build());
            }
            b
        };
        let mut configured_dns = self
            .dns_servers
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        #[cfg(target_os = "android")]
        if configured_dns.is_empty() {
            configured_dns = crate::netbind::fallback_public_dns();
        }
        let tun_plan = if self.relay_only {
            None
        } else {
            crate::netbind::plan(&self.relays).await
        };
        if configured_dns.is_empty()
            && let Some(ref plan) = tun_plan
        {
            configured_dns.clone_from(&plan.fallback_dns);
        }
        let mut recorded_physical: Option<Vec<std::net::Ipv4Addr>> = None;
        let endpoint = if let Some(ref plan) = tun_plan
            && !plan.physical_v4.is_empty()
            && let Some(physical_builder) = crate::netbind::apply_physical_binds(
                make_base_builder(&configured_dns),
                &plan.physical_v4,
            )
            && let Ok(bound) = physical_builder.bind().await
        {
            recorded_physical = Some(plan.physical_v4.clone());
            bound
        } else {
            make_base_builder(&configured_dns)
                .bind()
                .await
                .map_err(ClientError::transport)?
        };
        *self
            .bound_physical_v4
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = recorded_physical;
        self.touch();
        *slot = Some(endpoint.clone());
        Ok(endpoint)
    }

    /// The endpoint if one is bound; never binds.
    async fn current(&self) -> Option<Endpoint> {
        self.endpoint.lock().await.clone()
    }

    /// Closes the endpoint; the next [`Transport::endpoint`] binds again.
    async fn release(&self) {
        let endpoint = self.endpoint.lock().await.take();
        *self
            .bound_physical_v4
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = None;
        if let Some(endpoint) = endpoint {
            endpoint.close().await;
        }
    }

    async fn physical_binds_changed(&self) -> bool {
        if self.relay_only {
            return false;
        }
        let previous = self
            .bound_physical_v4
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let next = crate::netbind::plan(&self.relays)
            .await
            .map(|plan| plan.physical_v4)
            .filter(|v| !v.is_empty());
        previous != next
    }

    /// Closes the endpoint if nothing has used it for `limit` and no tunnel
    /// is being opened. Checked under the endpoint's lock: a tunnel that
    /// starts opening now waits and then binds a new endpoint.
    async fn release_if_idle(&self, limit: Duration) -> bool {
        let mut slot = self.endpoint.lock().await;
        if slot.is_none() || self.opening.load(Ordering::SeqCst) > 0 || self.idle_for() < limit {
            return false;
        }
        if let Some(endpoint) = slot.take() {
            *self
                .bound_physical_v4
                .lock()
                .unwrap_or_else(PoisonError::into_inner) = None;
            endpoint.close().await;
        }
        true
    }

    fn touch(&self) {
        *self
            .last_used
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Instant::now();
    }

    fn idle_for(&self) -> Duration {
        self.last_used
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .elapsed()
    }
}

/// Counts a tunnel being opened, so the endpoint is not closed under it.
struct Opening(Arc<Transport>);

impl Opening {
    fn new(transport: &Arc<Transport>) -> Self {
        transport.opening.fetch_add(1, Ordering::SeqCst);
        transport.touch();
        Self(transport.clone())
    }
}

impl Drop for Opening {
    fn drop(&mut self) {
        self.0.touch();
        self.0.opening.fetch_sub(1, Ordering::SeqCst);
    }
}

type SharedTunnels = tokio::sync::Mutex<std::collections::HashMap<String, Tunnel>>;

/// Closes idle shared tunnels, then the endpoint once nothing uses it.
/// Holds only weak references: it ends with the connector.
async fn watch_idle(
    transport: Weak<Transport>,
    shared: Weak<SharedTunnels>,
    tunnels: Weak<Mutex<Vec<Weak<TunnelShared>>>>,
    limits: IdleLimits,
) {
    loop {
        sleep(limits.check).await;
        let (Some(transport), Some(shared), Some(tunnels)) =
            (transport.upgrade(), shared.upgrade(), tunnels.upgrade())
        else {
            return;
        };
        // Holding the shared map keeps `Connector::tunnel` from opening a
        // tunnel on an endpoint that is about to close.
        let mut shared = shared.lock().await;
        shared.retain(|_, tunnel| !tunnel.is_closed());
        let idle: Vec<String> = shared
            .iter()
            .filter(|(_, tunnel)| tunnel.idle_for() >= limits.tunnel)
            .map(|(node, _)| node.clone())
            .collect();
        for node in idle {
            if let Some(tunnel) = shared.remove(&node) {
                debug!(%node, "closing an idle tunnel");
                tunnel.close();
            }
        }
        let in_use = {
            let mut tunnels = tunnels.lock().unwrap_or_else(PoisonError::into_inner);
            tunnels.retain(|tunnel| tunnel.upgrade().is_some_and(|tunnel| !tunnel.is_closed()));
            !tunnels.is_empty()
        };
        if in_use {
            transport.touch();
        } else if transport.release_if_idle(limits.endpoint).await {
            debug!("closed the idle endpoint");
        }
    }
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
        let transport = Arc::new(Transport {
            secret: SecretKey::from_bytes(&identity.secret_bytes()),
            relays: urls,
            relay_only: options.relay_only,
            dns_servers: RwLock::new(options.dns_servers),
            bound_physical_v4: Mutex::new(None),
            endpoint: tokio::sync::Mutex::new(None),
            last_used: Mutex::new(Instant::now()),
            opening: AtomicUsize::new(0),
            closed: AtomicBool::new(false),
        });
        // Bind now, so a broken network setup shows up here.
        transport.endpoint().await?;
        let shared: Arc<SharedTunnels> = Arc::default();
        let tunnels: Arc<Mutex<Vec<Weak<TunnelShared>>>> = Arc::default();
        let endpoints: Arc<Mutex<Vec<Weak<EndpointState>>>> = Arc::default();
        let idle = tokio::spawn(watch_idle(
            Arc::downgrade(&transport),
            Arc::downgrade(&shared),
            Arc::downgrade(&tunnels),
            options.idle,
        ));
        Ok(Self {
            transport,
            api,
            device_id: device_id.to_owned(),
            certificates: Arc::new(RwLock::new(Vec::new())),
            shared,
            tunnels,
            endpoints,
            relay_only: options.relay_only,
            recent_backup: Arc::default(),
            _idle: Arc::new(AbortOnDrop(idle)),
        })
    }

    /// Updates the DNS servers used when binding or rebinding the QUIC endpoint.
    pub fn set_dns_servers(&self, dns_servers: Vec<std::net::IpAddr>) {
        *self
            .transport
            .dns_servers
            .write()
            .unwrap_or_else(PoisonError::into_inner) = dns_servers;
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
        let endpoint = ServiceEndpoint::start(self.clone(), node_id, service, bind).await?;
        let mut endpoints = self
            .endpoints
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        endpoints.retain(|existing| existing.strong_count() > 0);
        endpoints.push(Arc::downgrade(&endpoint.state));
        Ok(endpoint)
    }

    /// Device certificates from node owners (for locked nodes), presented
    /// with every new tunnel. See `palveni_connect_proto::cert`.
    pub fn set_certificates(&self, certificates: Vec<String>) {
        *self
            .certificates
            .write()
            .unwrap_or_else(PoisonError::into_inner) = certificates;
    }

    /// Uses a certificate list shared with the caller (for bindings that
    /// keep their own and change it while the connector runs).
    pub fn with_shared_certificates(mut self, certificates: Arc<RwLock<Vec<String>>>) -> Self {
        self.certificates = certificates;
        self
    }

    /// The node's lock, read through the tunnel (see [`crate::lock`]).
    pub async fn node_lock(&self, node_id: &str) -> Result<NodeLock, ClientError> {
        self.lock_request(node_id, ClientFrame::LockStatus).await
    }

    /// Sets the first lock of a node that has none: only from the owner's
    /// device, within 30 minutes of the node enrolling with the code it
    /// showed. Certify this device with one of `keys` and present the
    /// certificate ([`Connector::set_certificates`]) first: once locked,
    /// the node closes tunnels of devices it no longer admits.
    pub async fn lock_node(
        &self,
        node_id: &str,
        keys: Vec<EndpointKey>,
    ) -> Result<NodeLock, ClientError> {
        self.lock_request(node_id, ClientFrame::SetLock { keys })
            .await
    }

    /// Changes a locked node's keys (rotate, add, remove: `keys` is the new
    /// set), signed with one of its current lock keys.
    pub async fn change_node_lock(
        &self,
        node_id: &str,
        lock_key: &SecretIdentity,
        keys: Vec<EndpointKey>,
    ) -> Result<NodeLock, ClientError> {
        let tunnel = self.tunnel(node_id).await?;
        let current = tunnel.lock_request(ClientFrame::LockStatus).await?;
        let change = crate::lock::sign_lock_change(
            lock_key,
            tunnel.node_key(),
            current.generation,
            keys,
            unix_now(),
        )?;
        tunnel
            .lock_request(ClientFrame::ChangeLock { change })
            .await
    }

    /// One lock request on the node's shared tunnel, retried once on a fresh
    /// tunnel if the shared one had died.
    async fn lock_request(
        &self,
        node_id: &str,
        request: ClientFrame,
    ) -> Result<NodeLock, ClientError> {
        let tunnel = self.tunnel(node_id).await?;
        match tunnel.lock_request(request.clone()).await {
            Err(ClientError::Closed(_) | ClientError::Timeout(_)) => {
                self.drop_tunnel(node_id).await;
                self.tunnel(node_id).await?.lock_request(request).await
            }
            other => other,
        }
    }

    /// The device's endpoint, bound again if it was closed while idle.
    pub async fn endpoint(&self) -> Result<Endpoint, ClientError> {
        self.transport.endpoint().await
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
        // Boxed: dialing holds a lot of state, and every caller awaits this.
        Box::pin(self.open_boxed(node_id, services)).await
    }

    async fn open_boxed(
        &self,
        node_id: &str,
        services: Option<ServiceScope>,
    ) -> Result<Tunnel, ClientError> {
        let request = GrantRequest {
            device_id: self.device_id.clone(),
            services: services.clone(),
        };
        let _opening = Opening::new(&self.transport);
        let (endpoint, mut reply) =
            tokio::try_join!(self.transport.endpoint(), self.api.grant(node_id, &request))?;
        // A node that has just started may not have published its home relay
        // yet; without it (or an address the transport still remembers)
        // there is nothing to dial, so wait for it briefly.
        for _ in 0..UNPUBLISHED_NODE_RETRIES {
            if self.has_route(&endpoint, &reply.node).await {
                break;
            }
            sleep(Duration::from_secs(1)).await;
            reply = self.api.grant(node_id, &request).await?;
        }
        if !self.has_route(&endpoint, &reply.node).await {
            return Err(ClientError::Timeout(
                "the node has not published a relay yet; it may be starting or offline",
            ));
        }
        let original = reply.node.relay_url.clone();
        if self
            .recent_backup
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .is_some_and(|hint| hint.applies(&reply.node))
        {
            std::mem::swap(&mut reply.node.relay_url, &mut reply.node.backup_relay_url);
        }
        let primary = reply.node.relay_url.clone();
        let budget = if reply.node.backup_relay_url.is_some() {
            PRIMARY_HEAD_START
        } else {
            CONNECT_TIMEOUT
        };
        let connection = match self.dial(&endpoint, &reply.node, budget).await {
            Ok(connection) => connection,
            Err(first) => {
                debug!(node = node_id, error = %first, "dial failed, retrying with fresh addresses");
                reply = self.api.grant(node_id, &request).await?;
                // A fresh grant may already have promoted the other relay.
                // Never invent a route from the general relay directory.
                if reply.node.relay_url == primary
                    && let Some(backup) = reply.node.backup_relay_url.take()
                {
                    reply.node.relay_url = Some(backup);
                }
                self.dial(&endpoint, &reply.node, CONNECT_TIMEOUT).await?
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
        if let Some(url) = &reply.node.relay_url {
            let mut hint = self
                .recent_backup
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if Some(url) != original.as_ref() {
                if !hint.as_ref().is_some_and(|h| {
                    h.node == reply.node.endpoint_id
                        && h.url == *url
                        && h.since.elapsed() < Duration::from_secs(300)
                }) {
                    *hint = Some(RelayHint {
                        node: reply.node.endpoint_id,
                        url: url.clone(),
                        since: Instant::now(),
                    });
                }
            } else if hint
                .as_ref()
                .is_some_and(|h| h.node == reply.node.endpoint_id)
            {
                *hint = None;
            }
        }
        let shared = Arc::new(TunnelShared {
            connection,
            node_id: node_id.to_owned(),
            node_key: reply.node.endpoint_id,
            expires_at: AtomicU64::new(expires_at),
            clock_offset: AtomicI64::new(
                i64::try_from(i128::from(node_time) - i128::from(unix_now())).unwrap_or(0),
            ),
            relay: AtomicBool::new(reply.relay),
            cancel: CancellationToken::new(),
            opened: Instant::now(),
            relay_only: self.relay_only,
            active: AtomicUsize::new(0),
            last_active: Mutex::new(Instant::now()),
        });
        self.tunnels
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(Arc::downgrade(&shared));
        let renewal = tokio::spawn(renew(shared.clone(), self.api.clone(), request, send, recv));
        Ok(Tunnel {
            shared,
            _renewal: Arc::new(AbortOnDrop(renewal)),
        })
    }

    /// Whether a node can be dialed: a home relay, an address from an older
    /// control server, or a direct address the transport still remembers.
    async fn has_route(&self, endpoint: &Endpoint, node: &NodeDial) -> bool {
        if node.relay_url.is_some() || !node.direct_addrs.is_empty() {
            return true;
        }
        let Ok(id) = EndpointId::from_bytes(node.endpoint_id.as_bytes()) else {
            return false;
        };
        endpoint.remote_info(id).await.is_some_and(|known| {
            known
                .into_addrs()
                .any(|info| matches!(info.into_addr(), TransportAddr::Ip(_)))
        })
    }

    /// Dials a node by its key and home relay. The control server hands out
    /// no addresses: the two ends exchange theirs inside the encrypted
    /// connection and move to a direct path. Direct addresses of the node
    /// the transport still knows from an earlier connection (learned from
    /// the node itself, kept in memory only) are tried again right away, so
    /// a reconnect need not wait for a new round of hole punching.
    async fn dial(
        &self,
        endpoint: &Endpoint,
        node: &NodeDial,
        budget: Duration,
    ) -> Result<Connection, ClientError> {
        let id = EndpointId::from_bytes(node.endpoint_id.as_bytes())
            .map_err(|error| ClientError::Invalid(error.to_string()))?;
        let mut addr = EndpointAddr::new(id);
        if let Some(url) = node.relay_url.as_deref().and_then(|url| url.parse().ok()) {
            addr = addr.with_relay_url(url);
        }
        // Older control servers still send addresses.
        for direct in &node.direct_addrs {
            if let Ok(direct) = direct.parse::<SocketAddr>() {
                addr = addr.with_ip_addr(direct);
            }
        }
        if let Some(known) = endpoint.remote_info(id).await {
            for info in known.into_addrs() {
                if let TransportAddr::Ip(direct) = info.into_addr() {
                    addr = addr.with_ip_addr(direct);
                }
            }
        }

        timeout(budget, endpoint.connect(addr, wire::ALPN))
            .await
            .map_err(|_| ClientError::Timeout("cannot reach the node"))?
            .map_err(ClientError::transport)
    }

    /// Closes every shared tunnel, and the endpoint too unless a tunnel
    /// opened with [`Connector::open`] still uses it. Service endpoints open
    /// both again on their next connection; meanwhile nothing keeps the
    /// network busy (call it when the app goes to the background for good).
    pub async fn close_tunnels(&self) {
        let mut shared = self.shared.lock().await;
        for (_, tunnel) in shared.drain() {
            tunnel.close();
        }
        if !self.has_live_tunnels() {
            self.transport.release_if_idle(Duration::ZERO).await;
        }
    }

    /// Whether the endpoint is bound right now (it is closed while idle).
    pub async fn is_bound(&self) -> bool {
        self.transport
            .current()
            .await
            .is_some_and(|endpoint| !endpoint.is_closed())
    }

    fn has_live_tunnels(&self) -> bool {
        let mut tunnels = self.tunnels.lock().unwrap_or_else(PoisonError::into_inner);
        tunnels.retain(|tunnel| tunnel.upgrade().is_some_and(|tunnel| !tunnel.is_closed()));
        !tunnels.is_empty()
    }

    /// Tells the transport the network changed (Wi-Fi to cellular, back from
    /// the background), so it re-checks paths now instead of after a timeout.
    /// Nothing to do while the endpoint is closed: the next one starts fresh.
    pub async fn network_changed(&self) {
        self.api.reset_connections();
        *self
            .recent_backup
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = None;
        if let Some(endpoint) = self.transport.current().await {
            if self.transport.physical_binds_changed().await {
                self.close_tunnels().await;
                self.transport.release().await;
            } else {
                endpoint.network_change().await;
            }
        }
        let live_endpoints: Vec<Arc<EndpointState>> = {
            let mut endpoints = self
                .endpoints
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            endpoints.retain(|entry| entry.strong_count() > 0);
            endpoints.iter().filter_map(Weak::upgrade).collect()
        };
        for endpoint in live_endpoints {
            let _ = endpoint.ensure_listening().await;
        }
    }

    /// Closes the tunnels and the endpoint; nothing served by this connector
    /// works afterwards.
    pub async fn close(&self) {
        self.transport.closed.store(true, Ordering::Relaxed);
        self.close_tunnels().await;
        self.transport.release().await;
    }
}

fn closed_reason(connection: &Connection, fallback: &str) -> ClientError {
    match connection.close_reason() {
        Some(reason) => ClientError::Closed(reason.to_string()),
        None => ClientError::Closed(fallback.to_owned()),
    }
}

struct AbortOnDrop(JoinHandle<()>);

impl std::fmt::Debug for AbortOnDrop {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("AbortOnDrop")
    }
}

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

struct TunnelShared {
    connection: Connection,
    node_id: String,
    node_key: EndpointKey,
    /// Grant expiry in the node's (= control server's) clock.
    expires_at: AtomicU64,
    clock_offset: AtomicI64,
    relay: AtomicBool,
    cancel: CancellationToken,
    /// When the tunnel opened, and whether direct paths are impossible
    /// (the connector was told never to use them).
    opened: Instant,
    relay_only: bool,
    /// Streams carrying a connection right now, and when the last one
    /// opened or ended: a shared tunnel idle for long is closed.
    active: AtomicUsize,
    last_active: Mutex<Instant>,
}

impl TunnelShared {
    fn node_now(&self) -> u64 {
        unix_now()
            .checked_add_signed(self.clock_offset.load(Ordering::Relaxed))
            .unwrap_or(0)
    }

    fn is_closed(&self) -> bool {
        self.connection.close_reason().is_some()
    }

    fn touch(&self) {
        *self
            .last_active
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Instant::now();
    }
}

/// Marks a stream of a tunnel as in use for as long as it is held.
struct StreamActivity(Arc<TunnelShared>);

impl StreamActivity {
    fn new(shared: &Arc<TunnelShared>) -> Self {
        shared.active.fetch_add(1, Ordering::SeqCst);
        shared.touch();
        Self(shared.clone())
    }
}

impl Drop for StreamActivity {
    fn drop(&mut self) {
        self.0.touch();
        self.0.active.fetch_sub(1, Ordering::SeqCst);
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

    /// The node's endpoint key (the QUIC handshake proved the node holds it).
    pub fn node_key(&self) -> EndpointKey {
        self.shared.node_key
    }

    /// Sends one lock request on a stream of its own and reads the answer.
    pub async fn lock_request(&self, request: ClientFrame) -> Result<NodeLock, ClientError> {
        let connection = &self.shared.connection;
        let (mut send, mut recv) = connection
            .open_bi()
            .await
            .map_err(|error| closed_reason(connection, &error.to_string()))?;
        wire::write_frame(&mut send, &request)
            .await
            .map_err(|error| closed_reason(connection, &error.to_string()))?;
        let answer = timeout(HELLO_TIMEOUT, wire::read_frame::<_, NodeFrame>(&mut recv))
            .await
            .map_err(|_| ClientError::Timeout("the node did not answer"))?
            .map_err(|error| closed_reason(connection, &error.to_string()))?;
        match answer {
            NodeFrame::LockState {
                keys,
                generation,
                first_lock_until,
            } => Ok(NodeLock {
                keys,
                generation,
                first_lock_until,
            }),
            // Nodes from before lock requests take every stream for an `open`.
            NodeFrame::Refused {
                code: RefusalCode::Protocol,
                message,
            } if message == "expected open" => Err(ClientError::Refused {
                code: RefusalCode::Protocol,
                message: "this node does not take lock requests yet; update it".into(),
            }),
            NodeFrame::Refused { code, message } => Err(ClientError::Refused { code, message }),
            other => Err(ClientError::Invalid(format!(
                "unexpected answer from the node: {other:?}"
            ))),
        }
    }

    /// Whether the node's owner lets this tunnel carry data over a relay.
    /// When false, streams work only once a direct path exists.
    pub fn relay_allowed(&self) -> bool {
        self.shared.relay.load(Ordering::Relaxed)
    }

    pub fn expires_at(&self) -> u64 {
        self.shared.expires_at.load(Ordering::Relaxed)
    }

    /// How long no stream has been open on this tunnel (zero while one is).
    pub fn idle_for(&self) -> Duration {
        if self.shared.active.load(Ordering::SeqCst) > 0 {
            return Duration::ZERO;
        }
        self.shared
            .last_active
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .elapsed()
    }

    fn activity(&self) -> StreamActivity {
        StreamActivity::new(&self.shared)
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
    ///
    /// Without a relay allowance the node serves streams only over a direct
    /// path. Right after a tunnel opens, the two ends may still be looking
    /// for one (the transport punches holes at most every few seconds per
    /// node, so a tunnel opened soon after another attempt can take that
    /// long); a stream refused for that reason in the first seconds is tried
    /// again once a direct path appears.
    pub async fn open_stream(
        &self,
        service: &str,
    ) -> Result<(SendStream, RecvStream), ClientError> {
        match self.open_stream_once(service).await {
            Err(ClientError::Refused {
                code: RefusalCode::DirectPathRequired,
                message,
            }) if self.may_still_go_direct() => {
                if self.wait_for_direct().await {
                    self.open_stream_once(service).await
                } else {
                    Err(ClientError::Refused {
                        code: RefusalCode::DirectPathRequired,
                        message,
                    })
                }
            }
            other => other,
        }
    }

    fn may_still_go_direct(&self) -> bool {
        !self.shared.relay_only
            && !self.relay_allowed()
            && self.shared.opened.elapsed() < DIRECT_SETTLE
            && self.path().kind != PathKind::Direct
    }

    /// Waits until the tunnel has a direct path, or its settling time ends.
    async fn wait_for_direct(&self) -> bool {
        let deadline = tokio::time::Instant::from_std(self.shared.opened + DIRECT_SETTLE);
        loop {
            if self.path().kind == PathKind::Direct {
                return true;
            }
            if tokio::time::Instant::now() >= deadline || self.is_closed() {
                return false;
            }
            sleep(Duration::from_millis(100)).await;
        }
    }

    fn can_pipeline_open_data(&self) -> bool {
        self.relay_allowed() || self.path().kind == PathKind::Direct
    }

    async fn open_stream_once(
        &self,
        service: &str,
    ) -> Result<(SendStream, RecvStream), ClientError> {
        let mut prefetch = Vec::new();
        let mut tcp_eof = false;
        let mut sent_prefetch = false;
        self.open_stream_pipelined(
            service,
            None,
            &mut prefetch,
            &mut tcp_eof,
            &mut sent_prefetch,
        )
        .await
    }

    /// Opens a stream to `service`, opportunistically coalescing the initial
    /// request bytes from `tcp` (or an already-drained `prefetch`) onto the
    /// QUIC stream while waiting for [`NodeFrame::Opened`] when the tunnel is
    /// already permitted to carry data.
    async fn open_stream_for_tcp(
        &self,
        service: &str,
        tcp: &TcpStream,
        prefetch: &mut Vec<u8>,
        tcp_eof: &mut bool,
        sent_prefetch: &mut bool,
    ) -> Result<(SendStream, RecvStream), ClientError> {
        match self
            .open_stream_pipelined(service, Some(tcp), prefetch, tcp_eof, sent_prefetch)
            .await
        {
            Err(ClientError::Refused {
                code: RefusalCode::DirectPathRequired,
                message,
            }) if self.may_still_go_direct() => {
                if self.wait_for_direct().await {
                    *sent_prefetch = false;
                    self.open_stream_pipelined(service, Some(tcp), prefetch, tcp_eof, sent_prefetch)
                        .await
                } else {
                    Err(ClientError::Refused {
                        code: RefusalCode::DirectPathRequired,
                        message,
                    })
                }
            }
            other => other,
        }
    }

    async fn open_stream_pipelined(
        &self,
        service: &str,
        tcp: Option<&TcpStream>,
        prefetch: &mut Vec<u8>,
        tcp_eof: &mut bool,
        sent_prefetch: &mut bool,
    ) -> Result<(SendStream, RecvStream), ClientError> {
        self.shared.touch();
        let connection = &self.shared.connection;
        let (mut send, mut recv) = connection
            .open_bi()
            .await
            .map_err(|error| closed_reason(connection, &error.to_string()))?;
        let open = ClientFrame::Open {
            service: service.to_owned(),
        };
        let mut open_bytes =
            wire::encode_frame(&open).map_err(|error| ClientError::Invalid(error.to_string()))?;

        let can_pipeline = tcp.is_some() && self.can_pipeline_open_data();
        if can_pipeline
            && !*tcp_eof
            && prefetch.len() < PREFETCH_MAX_BYTES
            && let Some(stream) = tcp
        {
            *tcp_eof = drain_ready_tcp(stream, prefetch);
        }

        if can_pipeline && (!prefetch.is_empty() || *tcp_eof) {
            open_bytes.extend_from_slice(prefetch);
            *sent_prefetch = true;
            send.write_all(&open_bytes)
                .await
                .map_err(|error| closed_reason(connection, &error.to_string()))?;
            send.flush()
                .await
                .map_err(|error| closed_reason(connection, &error.to_string()))?;
            if *tcp_eof {
                let _ = send.finish();
            }
        } else {
            send.write_all(&open_bytes)
                .await
                .map_err(|error| closed_reason(connection, &error.to_string()))?;
            send.flush()
                .await
                .map_err(|error| closed_reason(connection, &error.to_string()))?;
        }

        let answer = timeout(OPEN_TIMEOUT, async {
            let mut frame_fut = std::pin::pin!(wire::read_frame::<_, NodeFrame>(&mut recv));
            loop {
                if can_pipeline
                    && !*sent_prefetch
                    && !*tcp_eof
                    && let Some(stream) = tcp
                {
                    tokio::select! {
                        biased;
                        res = &mut frame_fut => break res,
                        ready = stream.readable() => {
                            if ready.is_ok() {
                                *tcp_eof = drain_ready_tcp(stream, prefetch);
                                if !prefetch.is_empty() {
                                    *sent_prefetch = true;
                                    if let Err(err) = send.write_all(prefetch).await {
                                        break Err(wire::FrameError::Io(err.into()));
                                    }
                                    if let Err(err) = send.flush().await {
                                        break Err(wire::FrameError::Io(err));
                                    }
                                    if *tcp_eof {
                                        let _ = send.finish();
                                    }
                                } else if *tcp_eof {
                                    *sent_prefetch = true;
                                    let _ = send.finish();
                                }
                            } else {
                                *tcp_eof = true;
                            }
                        }
                    }
                } else {
                    break frame_fut.await;
                }
            }
        })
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
            let mut consecutive_errors: usize = 0;
            loop {
                let accepted = tokio::select! {
                    () = stop.cancelled() => break,
                    accepted = listener.accept() => accepted,
                };
                let (mut tcp, peer) = match accepted {
                    Ok(pair) => {
                        consecutive_errors = 0;
                        pair
                    }
                    Err(error) => {
                        consecutive_errors = consecutive_errors.saturating_add(1);
                        if is_transient_accept_error(&error) && consecutive_errors < 8 {
                            tokio::task::yield_now().await;
                            continue;
                        }
                        warn!(%service, %error, "forward listener failed");
                        tokio::select! {
                            () = stop.cancelled() => break,
                            () = sleep(Duration::from_millis(100)) => continue,
                        }
                    }
                };
                let _ = tcp.set_nodelay(true);
                let (tunnel, service) = (tunnel.clone(), service.clone());
                tokio::spawn(async move {
                    let mut prefetch = Vec::new();
                    let mut tcp_eof = false;
                    let mut sent_prefetch = false;
                    match tunnel
                        .open_stream_for_tcp(
                            &service,
                            &tcp,
                            &mut prefetch,
                            &mut tcp_eof,
                            &mut sent_prefetch,
                        )
                        .await
                    {
                        Ok((send, recv)) => {
                            let _activity = tunnel.activity();
                            let unsent = if sent_prefetch {
                                &[][..]
                            } else {
                                prefetch.as_slice()
                            };
                            if let Err(error) =
                                bridge_tcp_quic(&mut tcp, send, recv, unsent, tcp_eof).await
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
    state: Arc<EndpointState>,
    _task: Arc<AbortOnDrop>,
}

enum ListenerControl {
    Rebind(tokio::sync::oneshot::Sender<Result<SocketAddr, ClientError>>),
    #[cfg(test)]
    SimulateDefunct(tokio::sync::oneshot::Sender<()>),
}

struct EndpointState {
    connector: Connector,
    node_id: String,
    service: String,
    local_addr: Mutex<SocketAddr>,
    ephemeral_port: bool,
    probes: Mutex<std::collections::HashMap<SocketAddr, tokio::sync::oneshot::Sender<()>>>,
    control_tx: tokio::sync::mpsc::Sender<ListenerControl>,
    rebind_guard: tokio::sync::Mutex<()>,
    last_error: Mutex<Option<String>>,
    stop: CancellationToken,
}

impl std::fmt::Debug for EndpointState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EndpointState")
            .field("node_id", &self.node_id)
            .field("service", &self.service)
            .field("local_addr", &self.local_addr())
            .finish_non_exhaustive()
    }
}

fn is_transient_accept_error(error: &std::io::Error) -> bool {
    matches!(
        error.kind(),
        std::io::ErrorKind::ConnectionAborted
            | std::io::ErrorKind::ConnectionReset
            | std::io::ErrorKind::Interrupted
            | std::io::ErrorKind::WouldBlock
    )
}

async fn bind_loopback_once(
    preferred: SocketAddr,
    ephemeral_fallback: bool,
) -> Result<(TcpListener, SocketAddr), ClientError> {
    match TcpListener::bind(preferred).await {
        Ok(listener) => {
            let addr = listener.local_addr().map_err(ClientError::transport)?;
            Ok((listener, addr))
        }
        Err(error) if error.kind() == std::io::ErrorKind::AddrInUse => {
            if ephemeral_fallback {
                let fallback = SocketAddr::new(preferred.ip(), 0);
                let listener = TcpListener::bind(fallback)
                    .await
                    .map_err(ClientError::transport)?;
                let addr = listener.local_addr().map_err(ClientError::transport)?;
                Ok((listener, addr))
            } else {
                Err(ClientError::PortInUse(preferred.port()))
            }
        }
        Err(error) => Err(ClientError::transport(error)),
    }
}

async fn rebind_loopback_with_backoff(
    preferred: SocketAddr,
    ephemeral_fallback: bool,
    stop: &CancellationToken,
) -> Option<(TcpListener, SocketAddr)> {
    let mut backoff = Duration::from_millis(50);
    loop {
        if let Ok(bound) = bind_loopback_once(preferred, ephemeral_fallback).await {
            return Some(bound);
        }
        tokio::select! {
            () = stop.cancelled() => return None,
            () = sleep(backoff) => {}
        }
        backoff = (backoff * 2).min(Duration::from_secs(2));
    }
}

impl EndpointState {
    fn local_addr(&self) -> SocketAddr {
        *self
            .local_addr
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn set_local_addr(&self, addr: SocketAddr) {
        *self
            .local_addr
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = addr;
    }

    fn take_probe(&self, peer: &SocketAddr) -> Option<tokio::sync::oneshot::Sender<()>> {
        self.probes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(peer)
    }

    fn remember(&self, error: &ClientError) {
        *self
            .last_error
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(error.to_string());
    }

    /// Verifies the loopback listener still accepts TCP connections (iOS XNU
    /// `sodefunct` can reclaim a listening socket silently during app
    /// suspension) without opening a remote stream, rebinding it if dead.
    async fn ensure_listening(&self) -> Result<(), ClientError> {
        if self.stop.is_cancelled() {
            return Err(ClientError::Closed("the endpoint was stopped".into()));
        }
        let _guard = self.rebind_guard.lock().await;
        if self.probe_once().await.is_ok() {
            return Ok(());
        }
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.control_tx
            .send(ListenerControl::Rebind(tx))
            .await
            .map_err(|_| ClientError::Closed("the endpoint stopped".into()))?;
        rx.await
            .map_err(|_| ClientError::Closed("the endpoint stopped".into()))??;
        Ok(())
    }

    async fn probe_once(&self) -> Result<(), ()> {
        let addr = self.local_addr();
        let socket = if addr.is_ipv4() {
            TcpSocket::new_v4()
        } else {
            TcpSocket::new_v6()
        }
        .map_err(|_| ())?;
        socket.bind(SocketAddr::new(addr.ip(), 0)).map_err(|_| ())?;
        let peer = socket.local_addr().map_err(|_| ())?;
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.probes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(peer, tx);
        match timeout(Duration::from_millis(100), socket.connect(addr)).await {
            Ok(Ok(stream)) => {
                let accepted = timeout(Duration::from_millis(100), rx).await;
                if matches!(accepted, Ok(Ok(()))) {
                    drop(stream);
                    return Ok(());
                }
                self.take_probe(&peer);
                drop(stream);
                Err(())
            }
            _ => {
                self.take_probe(&peer);
                Err(())
            }
        }
    }

    /// Opens a bare stream without local TCP payload (used by [`ServiceEndpoint::warm_up`]),
    /// retrying once on a fresh tunnel if the shared one died.
    async fn open_warm_up_stream(&self) -> Result<(), ClientError> {
        let tunnel = self.connector.tunnel(&self.node_id).await?;
        match tunnel.open_stream(&self.service).await {
            Ok(_) => Ok(()),
            Err(ClientError::Closed(_) | ClientError::Timeout(_)) => {
                self.connector.drop_tunnel(&self.node_id).await;
                let tunnel = self.connector.tunnel(&self.node_id).await?;
                tunnel.open_stream(&self.service).await.map(drop)
            }
            Err(ClientError::Refused {
                code: RefusalCode::DirectPathRequired,
                ..
            }) if tunnel.path().kind == PathKind::Direct => {
                // `iroh` 1.6 leaves a new connection's validated IP path in Backup on
                // the node when a zombie connection from our previous network only just
                // closed (`RemoteStateActor` clears `selected_path` only once all
                // connections from this EndpointId close). Closing this tunnel empties
                // the node's connection set so the next tunnel selects the direct path.
                self.connector.drop_tunnel(&self.node_id).await;
                sleep(Duration::from_millis(60)).await;
                let tunnel = self.connector.tunnel(&self.node_id).await?;
                tunnel.open_stream(&self.service).await.map(drop)
            }
            Err(error) => Err(error),
        }
    }

    /// Opens a stream for an accepted local TCP connection, retrying once on a
    /// fresh tunnel if the shared one died before non-idempotent payload bytes
    /// could have reached the node.
    async fn open_stream_for_tcp(
        &self,
        tcp: &TcpStream,
        prefetch: &mut Vec<u8>,
        tcp_eof: &mut bool,
        sent_prefetch: &mut bool,
    ) -> Result<(StreamActivity, SendStream, RecvStream), ClientError> {
        let tunnel = self.connector.tunnel(&self.node_id).await?;
        let (tunnel, (send, recv)) = match tunnel
            .open_stream_for_tcp(&self.service, tcp, prefetch, tcp_eof, sent_prefetch)
            .await
        {
            Ok(stream) => (tunnel, stream),
            Err(error @ (ClientError::Closed(_) | ClientError::Timeout(_))) => {
                self.connector.drop_tunnel(&self.node_id).await;
                if *sent_prefetch && !is_safe_to_replay_prefetch(prefetch) {
                    return Err(error);
                }
                *sent_prefetch = false;
                let tunnel = self.connector.tunnel(&self.node_id).await?;
                let stream = tunnel
                    .open_stream_for_tcp(&self.service, tcp, prefetch, tcp_eof, sent_prefetch)
                    .await?;
                (tunnel, stream)
            }
            Err(ClientError::Refused {
                code: RefusalCode::DirectPathRequired,
                ..
            }) if tunnel.path().kind == PathKind::Direct => {
                // Node refused before connecting to the upstream TCP target because a
                // zombie connection from our previous network pinned `selected_path`.
                self.connector.drop_tunnel(&self.node_id).await;
                sleep(Duration::from_millis(60)).await;
                *sent_prefetch = false;
                let tunnel = self.connector.tunnel(&self.node_id).await?;
                let stream = tunnel
                    .open_stream_for_tcp(&self.service, tcp, prefetch, tcp_eof, sent_prefetch)
                    .await?;
                (tunnel, stream)
            }
            Err(error) => return Err(error),
        };
        Ok((tunnel.activity(), send, recv))
    }
}

fn drain_ready_tcp(tcp: &TcpStream, buf: &mut Vec<u8>) -> bool {
    let mut chunk = [0u8; 16 * 1024];
    while buf.len() < PREFETCH_MAX_BYTES {
        let limit = (PREFETCH_MAX_BYTES - buf.len()).min(chunk.len());
        match tcp.try_read(&mut chunk[..limit]) {
            Ok(0) => return true,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
            Err(ref error) if error.kind() == std::io::ErrorKind::WouldBlock => return false,
            Err(_) => return false,
        }
    }
    false
}

fn is_safe_to_replay_prefetch(prefetch: &[u8]) -> bool {
    prefetch.is_empty()
        || prefetch.starts_with(b"GET ")
        || prefetch.starts_with(b"HEAD ")
        || prefetch.starts_with(b"OPTIONS ")
        || prefetch.starts_with(b"PROPFIND ")
}

async fn bridge_tcp_quic(
    tcp: &mut TcpStream,
    mut send: SendStream,
    recv: RecvStream,
    unsent_prefetch: &[u8],
    tcp_eof: bool,
) -> std::io::Result<()> {
    if !unsent_prefetch.is_empty() {
        send.write_all(unsent_prefetch).await?;
        send.flush().await?;
    }
    if tcp_eof {
        let _ = send.finish();
        let mut reader = BufReader::with_capacity(STREAM_COPY_BUFFER_BYTES, recv);
        tokio::io::copy_buf(&mut reader, tcp).await?;
        let _ = tcp.shutdown().await;
        Ok(())
    } else {
        let mut quic = tokio::io::join(recv, send);
        tokio::io::copy_bidirectional_with_sizes(
            tcp,
            &mut quic,
            STREAM_COPY_BUFFER_BYTES,
            STREAM_COPY_BUFFER_BYTES,
        )
        .await
        .map(drop)
    }
}

impl std::fmt::Debug for ServiceEndpoint {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ServiceEndpoint")
            .field("local_addr", &self.local_addr())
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
        let (control_tx, mut control_rx) = tokio::sync::mpsc::channel(4);
        let state = Arc::new(EndpointState {
            connector,
            node_id: node_id.to_owned(),
            service: service.to_owned(),
            local_addr: Mutex::new(local_addr),
            ephemeral_port: bind.port() == 0,
            probes: Mutex::new(std::collections::HashMap::new()),
            control_tx,
            rebind_guard: tokio::sync::Mutex::new(()),
            last_error: Mutex::new(None),
            stop: CancellationToken::new(),
        });
        let task_state = state.clone();
        let task = tokio::spawn(async move {
            let mut listener = Some(listener);
            let mut consecutive_errors: usize = 0;
            loop {
                let Some(active) = listener.as_ref() else {
                    let wanted = task_state.local_addr();
                    let Some((rebound, actual)) = rebind_loopback_with_backoff(
                        wanted,
                        task_state.ephemeral_port,
                        &task_state.stop,
                    )
                    .await
                    else {
                        break;
                    };
                    task_state.set_local_addr(actual);
                    consecutive_errors = 0;
                    listener = Some(rebound);
                    continue;
                };
                tokio::select! {
                    () = task_state.stop.cancelled() => break,
                    Some(cmd) = control_rx.recv() => {
                        match cmd {
                            ListenerControl::Rebind(reply) => {
                                // Drop the defunct listener first so the kernel releases its port.
                                listener = None;
                                let wanted = task_state.local_addr();
                                match bind_loopback_once(wanted, task_state.ephemeral_port).await {
                                    Ok((rebound, actual)) => {
                                        task_state.set_local_addr(actual);
                                        consecutive_errors = 0;
                                        listener = Some(rebound);
                                        let _ = reply.send(Ok(actual));
                                    }
                                    Err(error) => {
                                        let _ = reply.send(Err(error));
                                    }
                                }
                            }
                            #[cfg(test)]
                            ListenerControl::SimulateDefunct(done) => {
                                // Drop the listener without exiting the loop, mimicking XNU sodefunct
                                // leaving the socket unable to accept until woken/rebound.
                                drop(listener.take());
                                let _ = done.send(());
                                // Wait for explicit Rebind or stop rather than auto-rebinding immediately,
                                // so tests can observe ECONNREFUSED and then trigger wake/warm_up recovery.
                                tokio::select! {
                                    () = task_state.stop.cancelled() => break,
                                    Some(ListenerControl::Rebind(reply)) = control_rx.recv() => {
                                        let wanted = task_state.local_addr();
                                        match bind_loopback_once(wanted, task_state.ephemeral_port).await {
                                            Ok((rebound, actual)) => {
                                                task_state.set_local_addr(actual);
                                                consecutive_errors = 0;
                                                listener = Some(rebound);
                                                let _ = reply.send(Ok(actual));
                                            }
                                            Err(error) => {
                                                let _ = reply.send(Err(error));
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    accepted = active.accept() => {
                        let (mut tcp, peer) = match accepted {
                            Ok(pair) => {
                                consecutive_errors = 0;
                                pair
                            }
                            Err(error) => {
                                consecutive_errors = consecutive_errors.saturating_add(1);
                                if is_transient_accept_error(&error) && consecutive_errors < 8 {
                                    tokio::task::yield_now().await;
                                    continue;
                                }
                                warn!(
                                    node = %task_state.node_id,
                                    service = %task_state.service,
                                    %error,
                                    "loopback listener failed, rebinding"
                                );
                                listener = None;
                                continue;
                            }
                        };
                        if let Some(probe) = task_state.take_probe(&peer) {
                            let _ = probe.send(());
                            continue;
                        }
                        let _ = tcp.set_nodelay(true);
                        let state = task_state.clone();
                        tokio::spawn(async move {
                            let mut prefetch = Vec::new();
                            let mut tcp_eof = false;
                            let mut sent_prefetch = false;
                            match state
                                .open_stream_for_tcp(
                                    &tcp,
                                    &mut prefetch,
                                    &mut tcp_eof,
                                    &mut sent_prefetch,
                                )
                                .await
                            {
                                Ok((_activity, send, recv)) => {
                                    let unsent = if sent_prefetch {
                                        &[][..]
                                    } else {
                                        prefetch.as_slice()
                                    };
                                    let _ =
                                        bridge_tcp_quic(&mut tcp, send, recv, unsent, tcp_eof)
                                            .await;
                                }
                                Err(error) => {
                                    warn!(node = %state.node_id, service = %state.service, %error, "cannot reach the service");
                                    state.remember(&error);
                                }
                            }
                        });
                    }
                }
            }
        });
        Ok(Self {
            state,
            _task: Arc::new(AbortOnDrop(task)),
        })
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.state.local_addr()
    }

    pub fn node_id(&self) -> &str {
        &self.state.node_id
    }

    pub fn service(&self) -> &str {
        &self.state.service
    }

    /// Opens (or reuses) the tunnel now and checks the service answers,
    /// instead of waiting for the first connection. Also verifies and
    /// restores the local loopback listener if the OS reclaimed it while
    /// suspended.
    pub async fn warm_up(&self) -> Result<(), ClientError> {
        if let Err(error) = self.state.ensure_listening().await {
            self.state.remember(&error);
            return Err(error);
        }
        let result = self.state.open_warm_up_stream().await;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn service_endpoint_recovers_reclaimed_loopback_listener() {
        let identity = SecretIdentity::generate().unwrap();
        let api = ControlApi::new("http://127.0.0.1:9").unwrap();
        let relays = RelayDirectory {
            signal: Vec::new(),
            data: Vec::new(),
        };
        let connector = Connector::bind(
            &identity,
            api,
            "dev_test",
            &relays,
            ConnectorOptions::default(),
        )
        .await
        .unwrap();

        let endpoint = connector
            .serve("node_test", "navidrome", "127.0.0.1:0".parse().unwrap())
            .await
            .unwrap();
        let initial_addr = endpoint.local_addr();
        assert!(endpoint.state.probe_once().await.is_ok());

        // 1) Simulate iOS XNU sodefunct reclaiming the listening socket during suspension.
        let (done_tx, done_rx) = tokio::sync::oneshot::channel();
        endpoint
            .state
            .control_tx
            .send(ListenerControl::SimulateDefunct(done_tx))
            .await
            .unwrap();
        done_rx.await.unwrap();
        assert!(tokio::net::TcpStream::connect(initial_addr).await.is_err());

        // Wake notification (`network_changed`) restores the exact same loopback port.
        connector.network_changed().await;
        assert_eq!(endpoint.local_addr(), initial_addr);
        assert!(endpoint.state.probe_once().await.is_ok());

        // 2) Simulate suspension again while another socket steals `initial_addr`:
        // an ephemeral endpoint seamlessly moves to a fresh free port.
        let (done_tx, done_rx) = tokio::sync::oneshot::channel();
        endpoint
            .state
            .control_tx
            .send(ListenerControl::SimulateDefunct(done_tx))
            .await
            .unwrap();
        done_rx.await.unwrap();
        let occupier = TcpListener::bind(initial_addr).await.unwrap();

        endpoint.state.ensure_listening().await.unwrap();
        let moved_addr = endpoint.local_addr();
        assert_ne!(moved_addr, initial_addr);
        assert!(endpoint.state.probe_once().await.is_ok());

        drop(occupier);
        endpoint.stop();
        connector.close().await;
    }
}
