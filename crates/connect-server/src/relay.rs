//! The two relays.
//!
//! Both are iroh relays and only ever forward end-to-end encrypted datagrams
//! between endpoints; neither can read a tunnel. They differ in who they
//! admit and how fast they let a client send:
//!
//! * **signal**: every registered endpoint of an enabled account, rate
//!   limited so it covers connection setup and hole punching but not media.
//! * **data**: media bandwidth, admitted per [`policy::relay_admission`],
//!   which says no to everyone while the operator switch is off. Each
//!   connection is still limited (50 Mbit/s by default), so one person
//!   cannot take the whole uplink from everyone else.
//!
//! Admission runs when an endpoint connects. Because settings, allowances and
//! shares change while connections stay open, admitted connections are
//! re-checked: by [`Relays::revalidate`] on the control server, and through
//! the heartbeat on an edge ([`Relays::connected`], [`Relays::disconnect`]).
//!
//! The control server decides from its own database ([`Decider::Local`]); an
//! edge relay asks the control server ([`Decider::Remote`]).

use std::collections::HashMap;
use std::num::NonZeroU32;
use std::sync::{Arc, Mutex, PoisonError, RwLock};
use std::time::Duration;

use anyhow::Context as _;
use iroh_base::EndpointId;
use iroh_relay::server::{
    Access, AccessControl, CertConfig, ClientRateLimit, ClientRequest, ConnectionId, QuicConfig,
    RelayConfig, RelayUrls, Server, ServerConfig, TlsConfig,
};
use palveni_connect_proto::EndpointKey;
use palveni_connect_proto::api::{RelayDirectory, RelayInfo, TierClients, TierEndpoints};
use palveni_connect_proto::time::unix_now;
use tracing::{debug, info, warn};

use crate::config::{RateLimit, RelayListener, RelaysConfig, TlsFiles};
use crate::edge::ControlLink;
use crate::policy::{self, RelayTier};
use crate::store::{Store, settings};

/// Who answers "may this endpoint use this relay".
#[derive(Debug, Clone)]
pub enum Decider {
    /// The control server's own database; `own` lists the relays this
    /// process runs (filled in once they are bound).
    Local {
        store: Store,
        own: Arc<RwLock<RelayDirectory>>,
    },
    /// An edge relay asks the control server.
    Remote(Arc<ControlLink>),
}

impl Decider {
    async fn allowed(&self, tier: RelayTier, endpoint: EndpointId) -> bool {
        let Ok(endpoint) = EndpointKey::from_bytes(*endpoint.as_bytes()) else {
            return false;
        };
        match self {
            Self::Local { store, own } => {
                // Every handshake costs a database lookup; bound them so a
                // flood of throwaway keys cannot crowd out the API.
                static IN_FLIGHT: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(32);
                let Ok(Ok(_permit)) =
                    tokio::time::timeout(Duration::from_secs(5), IN_FLIGHT.acquire()).await
                else {
                    warn!(
                        tier = tier.as_str(),
                        "too many relay admissions in flight, refusing"
                    );
                    return false;
                };
                let own = own.read().unwrap_or_else(PoisonError::into_inner).clone();
                store
                    .call(move |c| {
                        let now = unix_now();
                        let settings = settings::load(c)?;
                        let current = crate::ops::current_relays(c, &own, &settings, now)?;
                        policy::relay_admission(c, &settings, &current, tier, &endpoint, now)
                    })
                    .await
                    .unwrap_or_else(|error| {
                        warn!(tier = tier.as_str(), %error, "relay admission failed, refusing");
                        false
                    })
            }
            Self::Remote(link) => link.admit(tier, endpoint).await,
        }
    }
}

/// Admission hook for one relay.
#[derive(Debug)]
pub struct TierAccess {
    tier: RelayTier,
    decider: Decider,
    /// Admitted connections, with an admission sequence number so the newest
    /// connection of an endpoint can be told from older ones.
    admitted: Mutex<HashMap<ConnectionId, (EndpointId, u64)>>,
}

impl TierAccess {
    fn new(tier: RelayTier, decider: Decider) -> Self {
        Self {
            tier,
            decider,
            admitted: Mutex::new(HashMap::new()),
        }
    }

    async fn allowed(&self, endpoint: EndpointId) -> bool {
        self.decider.allowed(self.tier, endpoint).await
    }

    fn snapshot(&self) -> Vec<(ConnectionId, EndpointId)> {
        self.admitted
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .map(|(connection, (endpoint, _))| (*connection, *endpoint))
            .collect()
    }

    /// Distinct endpoints connected right now.
    fn clients(&self) -> u64 {
        let admitted = self.admitted.lock().unwrap_or_else(PoisonError::into_inner);
        let endpoints: std::collections::HashSet<&EndpointId> =
            admitted.values().map(|(endpoint, _)| endpoint).collect();
        u64::try_from(endpoints.len()).unwrap_or(u64::MAX)
    }

    /// Connections of endpoints that also hold a newer one.
    fn superseded(&self) -> Vec<(ConnectionId, EndpointId)> {
        let admitted = self.admitted.lock().unwrap_or_else(PoisonError::into_inner);
        let mut newest: HashMap<EndpointId, u64> = HashMap::new();
        for (endpoint, sequence) in admitted.values() {
            let entry = newest.entry(*endpoint).or_insert(*sequence);
            *entry = (*entry).max(*sequence);
        }
        admitted
            .iter()
            .filter(|(_, (endpoint, sequence))| newest.get(endpoint) != Some(sequence))
            .map(|(connection, (endpoint, _))| (*connection, *endpoint))
            .collect()
    }
}

impl AccessControl for TierAccess {
    async fn on_connect(&self, request: &ClientRequest) -> Access {
        let endpoint = request.endpoint_id();
        if self.allowed(endpoint).await {
            debug!(tier = self.tier.as_str(), endpoint = %endpoint.fmt_short(), "relay client admitted");
            static SEQUENCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let sequence = SEQUENCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            self.admitted
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(request.connection_id(), (endpoint, sequence));
            Access::Allow
        } else {
            debug!(tier = self.tier.as_str(), endpoint = %endpoint.fmt_short(), "relay client refused");
            Access::Deny {
                reason: Some(format!(
                    "this endpoint may not use the {} relay",
                    self.tier.as_str()
                )),
            }
        }
    }

    fn on_disconnect(&self, _endpoint_id: EndpointId, connection_id: ConnectionId) {
        self.admitted
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&connection_id);
    }
}

struct RelayInstance {
    tier: RelayTier,
    url: String,
    server: Server,
    access: Arc<TierAccess>,
    /// What each connection may send; `None` is unlimited.
    rate_limit: Option<RateLimit>,
}

/// The running relays.
pub struct Relays {
    name: String,
    region: Option<String>,
    signal: Option<RelayInstance>,
    data: Option<RelayInstance>,
}

impl std::fmt::Debug for Relays {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Relays")
            .field("directory", &self.directory())
            .finish()
    }
}

impl Relays {
    pub async fn start(config: &RelaysConfig, decider: Decider) -> anyhow::Result<Self> {
        let tls = config.tls.as_ref();
        let signal = match &config.signal {
            Some(listener) => Some(spawn(RelayTier::Signal, listener, tls, decider.clone()).await?),
            None => None,
        };
        let data = match &config.data {
            Some(listener) => Some(spawn(RelayTier::Data, listener, tls, decider).await?),
            None => None,
        };
        Ok(Self {
            name: config.name.clone().unwrap_or_else(|| "local".to_owned()),
            region: config.region.clone(),
            signal,
            data,
        })
    }

    fn instances(&self) -> impl Iterator<Item = &RelayInstance> {
        [&self.signal, &self.data].into_iter().flatten()
    }

    /// The relays running here, whatever the current settings.
    pub fn directory(&self) -> RelayDirectory {
        let info = |relay: &Option<RelayInstance>| {
            relay
                .iter()
                .map(|relay| RelayInfo {
                    url: relay.url.clone(),
                    name: self.name.clone(),
                    region: self.region.clone(),
                })
                .collect()
        };
        RelayDirectory {
            signal: info(&self.signal),
            data: info(&self.data),
        }
    }

    /// The per-connection limit of each relay running here (`None`:
    /// unlimited).
    pub fn rate_limits(&self) -> Vec<(RelayTier, Option<RateLimit>)> {
        self.instances()
            .map(|relay| (relay.tier, relay.rate_limit))
            .collect()
    }

    /// How many clients each relay has connected right now (a gauge kept by
    /// the admission hook; nothing per client leaves this process).
    pub fn client_counts(&self) -> Vec<TierClients> {
        self.instances()
            .map(|relay| TierClients {
                tier: relay.tier,
                clients: relay.access.clients(),
            })
            .collect()
    }

    /// Endpoints currently connected, per tier (for an edge heartbeat).
    pub fn connected(&self) -> Vec<TierEndpoints> {
        self.instances()
            .map(|relay| {
                let mut endpoints: Vec<EndpointKey> = relay
                    .access
                    .snapshot()
                    .into_iter()
                    .filter_map(|(_, endpoint)| EndpointKey::from_bytes(*endpoint.as_bytes()).ok())
                    .collect();
                endpoints.sort();
                endpoints.dedup();
                TierEndpoints {
                    tier: relay.tier,
                    endpoints,
                }
            })
            .collect()
    }

    /// Disconnects every connection of the given endpoints on one tier.
    pub fn disconnect(&self, tier: RelayTier, endpoints: &[EndpointKey]) -> usize {
        let mut closed = 0;
        for relay in self.instances().filter(|relay| relay.tier == tier) {
            let Some(service) = relay.server.relay_service() else {
                continue;
            };
            for (connection, endpoint) in relay.access.snapshot() {
                if endpoints
                    .iter()
                    .any(|key| key.as_bytes() == endpoint.as_bytes())
                    && service.clients().disconnect(endpoint, Some(connection))
                {
                    closed += 1;
                }
            }
        }
        closed
    }

    /// Keeps only the newest connection of each endpoint. A relay limits the
    /// rate per connection; several parallel connections with one key would
    /// multiply the signal relay's allowance. Returns how many were closed.
    pub fn drop_superseded(&self) -> usize {
        let mut closed = 0;
        for relay in self.instances() {
            let Some(service) = relay.server.relay_service() else {
                continue;
            };
            for (connection, endpoint) in relay.access.superseded() {
                if service.clients().disconnect(endpoint, Some(connection)) {
                    closed += 1;
                }
            }
        }
        closed
    }

    /// Disconnects everyone (an edge that was disabled or removed).
    pub fn disconnect_all(&self) -> usize {
        let mut closed = 0;
        for relay in self.instances() {
            let Some(service) = relay.server.relay_service() else {
                continue;
            };
            for (connection, endpoint) in relay.access.snapshot() {
                if service.clients().disconnect(endpoint, Some(connection)) {
                    closed += 1;
                }
            }
        }
        closed
    }

    /// Disconnects admitted endpoints that no longer pass admission.
    /// Returns how many connections were closed.
    pub async fn revalidate(&self) -> usize {
        let mut closed = 0;
        for relay in self.instances() {
            let Some(service) = relay.server.relay_service() else {
                continue;
            };
            let mut verdicts: HashMap<EndpointId, bool> = HashMap::new();
            for (connection, endpoint) in relay.access.snapshot() {
                let allowed = match verdicts.get(&endpoint) {
                    Some(allowed) => *allowed,
                    None => {
                        let allowed = relay.access.allowed(endpoint).await;
                        verdicts.insert(endpoint, allowed);
                        allowed
                    }
                };
                if !allowed && service.clients().disconnect(endpoint, Some(connection)) {
                    info!(
                        tier = relay.tier.as_str(),
                        endpoint = %endpoint.fmt_short(),
                        "relay access withdrawn, disconnected"
                    );
                    closed += 1;
                }
            }
        }
        closed
    }

    pub async fn shutdown(self) {
        for relay in [self.signal, self.data].into_iter().flatten() {
            if let Err(error) = relay.server.shutdown().await {
                warn!(tier = relay.tier.as_str(), ?error, "relay shutdown failed");
            }
        }
    }
}

async fn spawn(
    tier: RelayTier,
    listener: &RelayListener,
    tls: Option<&TlsFiles>,
    decider: Decider,
) -> anyhow::Result<RelayInstance> {
    let access = Arc::new(TierAccess::new(tier, decider));
    // Bind first so a configured port of 0 still yields a usable URL.
    let http_listener = std::net::TcpListener::bind(listener.http_bind).with_context(|| {
        format!(
            "cannot bind the {} relay on {}",
            tier.as_str(),
            listener.http_bind
        )
    })?;
    http_listener.set_nonblocking(true)?;
    let http_addr = http_listener.local_addr()?;
    let mut relay = RelayConfig::from_http_listener(http_listener)?;
    relay.access = access.clone();

    // The relay reads what each connection sends at this rate (iroh's
    // per-client limit), whatever the endpoint at the other end.
    let rate_limit = listener.rate_limit(tier);
    if let Some(limit) = rate_limit {
        let rate =
            NonZeroU32::new(limit.bytes_per_second).context("the relay rate must not be 0")?;
        let mut client = ClientRateLimit::new(rate);
        client.max_burst_bytes = NonZeroU32::new(limit.burst_bytes.max(limit.bytes_per_second));
        relay.limits.client_rx = Some(client);
    }

    let mut config = ServerConfig::default();
    let url = match tls {
        Some(files) => {
            let https_bind = listener
                .https_bind
                .context("https_bind is required with TLS")?;
            relay.tls = Some(TlsConfig::new(
                https_bind,
                CertConfig::Manual {
                    server_config: tls_server_config(files)?,
                },
            ));
            if let Some(quic_bind) = listener.quic_bind {
                let mut quic = QuicConfig::new(quic_bind);
                quic.server_config = Some(tls_server_config(files)?);
                config.quic = Some(quic);
            }
            listener
                .public_url
                .clone()
                .unwrap_or_else(|| format!("https://{https_bind}"))
        }
        None => listener
            .public_url
            .clone()
            .unwrap_or_else(|| format!("http://{http_addr}")),
    };
    let relay_url: iroh_base::RelayUrl = url
        .parse()
        .with_context(|| format!("invalid relay URL {url}"))?;
    // Clients sign the URL they dialed (relay protocol v3), so a handshake
    // made for another relay cannot be replayed here.
    relay.relay_urls = Some(RelayUrls::new([relay_url.clone()])?);
    config.relay = Some(relay);

    let server = Server::spawn(config)
        .await
        .with_context(|| format!("cannot start the {} relay", tier.as_str()))?;
    // Report the URL the way iroh writes it, so it compares equal to the
    // relay URL endpoints publish.
    let url = relay_url.to_string();
    match rate_limit {
        Some(limit) => info!(
            tier = tier.as_str(),
            %url,
            bytes_per_second = limit.bytes_per_second,
            burst_bytes = limit.burst_bytes,
            "relay listening"
        ),
        None => info!(tier = tier.as_str(), %url, "relay listening, connections unlimited"),
    }
    Ok(RelayInstance {
        tier,
        url,
        server,
        access,
        rate_limit,
    })
}

fn tls_server_config(files: &TlsFiles) -> anyhow::Result<rustls::ServerConfig> {
    use rustls::pki_types::pem::PemObject;
    use rustls::pki_types::{CertificateDer, PrivateKeyDer};

    let certs = CertificateDer::pem_file_iter(&files.cert_path)
        .with_context(|| format!("cannot read {}", files.cert_path.display()))?
        .collect::<Result<Vec<_>, _>>()
        .with_context(|| format!("invalid certificate {}", files.cert_path.display()))?;
    let key = PrivateKeyDer::from_pem_file(&files.key_path)
        .with_context(|| format!("invalid key {}", files.key_path.display()))?;
    #[expect(
        deprecated,
        reason = "ring is intentionally used instead of aws-lc-rs for cross-platform static builds"
    )]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut config = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()?
        .with_no_client_auth()
        .with_single_cert(certs, key)?;
    config.alpn_protocols = Vec::new();
    Ok(config)
}
