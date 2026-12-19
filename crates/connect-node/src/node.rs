//! The running node: keeps in touch with the control server and serves
//! tunnels.
//!
//! A tunnel is one QUIC connection from a client app. The node admits it only
//! when the grant on its control stream verifies against the pinned server
//! key, names this node, and names the very client key the QUIC handshake
//! authenticated; then each further stream names a service the grant covers.
//! When the grant does not allow relayed data (the owner has no data-relay
//! allowance), streams are served only over a direct path.
//!
//! With the node lock on, a tunnel also needs a device certificate from one
//! of the lock keys. Lock requests travel on streams of their own (see
//! `crate::lock` for where the keys may come from).

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError, RwLock};
use std::time::Duration;

use iroh::endpoint::{Connection, Incoming, RecvStream, SendStream, VarInt, presets};
use iroh::{Endpoint, RelayConfig, RelayMode, RelayUrl, SecretKey, Watcher as _};
use palveni_connect_proto::api::{
    DialInfo, NodeCredentials, NodeSync, NodeSyncReply, Revocation, ServiceInfo,
};
use palveni_connect_proto::cert::{MAX_CERTIFICATES, verify_certificate};
use palveni_connect_proto::grant::{CLOCK_SKEW_SECS, GrantError, MAX_GRANT_LIFETIME_SECS};
use palveni_connect_proto::lock::{check_key_count, normalize_keys, verify_lock_change};
use palveni_connect_proto::time::unix_now;
use palveni_connect_proto::wire::{self, ClientFrame, NodeFrame, RefusalCode, close};
use palveni_connect_proto::{EndpointKey, GrantClaims, SecretIdentity, ServiceScope, verify_grant};
use tokio::net::TcpStream;
use tokio::sync::{Notify, OwnedSemaphorePermit, Semaphore, watch};
use tokio::task::JoinHandle;
use tokio::time::{Instant, sleep, sleep_until, timeout};
use tokio_util::sync::CancellationToken;
use tracing::{debug, error, info, warn};

use crate::config::{LockConfig, ServiceConfig, validate_services};
use crate::control::{ControlClient, ControlError};
use crate::lock::{LockState, Reconciled};

mod meter;

/// Timings, limits and the lock; the defaults suit production, tests
/// shorten the timings.
#[derive(Debug, Clone)]
pub struct NodeOptions {
    /// `[lock]` of node.toml: lock keys (local access, see `crate::lock`)
    /// and devices refused whatever they present. Off by default.
    pub lock: LockConfig,
    /// Lock keys of the enrollment configuration (`PALVENI_NODE_LOCK_KEYS`),
    /// taken only when no lock state is stored yet.
    pub initial_lock_keys: Vec<EndpointKey>,
    /// Where the lock state is kept (`lock.json` in the data directory);
    /// `None` keeps it in memory only.
    pub lock_file: Option<PathBuf>,
    /// For a node without stored lock state: until when (Unix seconds) its
    /// owner's app may set the first lock over a tunnel. Set for a node that
    /// enrolled with the code it showed, 30 minutes after enrolling.
    pub first_lock_until: Option<u64>,
    pub sync_every: Duration,
    pub suspended_retry: Duration,
    /// How long a stream waits for a direct path when relayed data is not allowed.
    pub direct_grace: Duration,
    /// How long a tunnel without relay allowance may lose its direct path
    /// before its streams are cut.
    pub relay_cutoff: Duration,
    pub handshake_timeout: Duration,
    /// How long a connected peer has to present its grant.
    pub hello_timeout: Duration,
    pub connect_timeout: Duration,
    pub max_tunnels: usize,
    /// Tunnels one device may hold; a newer one closes the oldest.
    pub max_tunnels_per_client: usize,
    pub max_pending_handshakes: usize,
    /// Handshakes in progress from one address (or one relayed key).
    pub max_pending_per_source: usize,
    /// Streams forwarded at once across all tunnels.
    pub max_streams: usize,
    /// Fixed UDP port for direct connections; 0 lets the system pick one.
    pub port: u16,
    /// Optional explicit host IP addresses to bind for direct UDP paths;
    /// empty lets the node filter virtual container bridges automatically.
    pub bind: Vec<std::net::IpAddr>,
    /// Optional explicit DNS servers (used on Android where the system
    /// nameserver list is supplied from ConnectivityManager without JNI).
    pub dns_servers: Vec<std::net::IpAddr>,
}

impl Default for NodeOptions {
    fn default() -> Self {
        Self {
            lock: LockConfig::default(),
            initial_lock_keys: Vec::new(),
            lock_file: None,
            first_lock_until: None,
            sync_every: Duration::from_secs(15),
            suspended_retry: Duration::from_secs(60),
            direct_grace: Duration::from_secs(10),
            relay_cutoff: Duration::from_secs(15),
            handshake_timeout: Duration::from_secs(10),
            connect_timeout: Duration::from_secs(10),
            hello_timeout: Duration::from_secs(5),
            max_tunnels: 256,
            max_tunnels_per_client: 4,
            max_pending_handshakes: 256,
            max_pending_per_source: 8,
            max_streams: 2048,
            port: 0,
            bind: Vec::new(),
            dns_servers: Vec::new(),
        }
    }
}

/// What a caller can observe about the node (tests, status output).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NodeStatus {
    pub synced: bool,
    pub suspended: bool,
    pub relays: Vec<String>,
    pub home_relay: Option<String>,
    pub tunnels: usize,
    /// The node lock is on.
    pub locked: bool,
    /// The lock's generation (goes up with every change).
    pub lock_generation: u64,
    /// When the control server last answered a sync (Unix seconds).
    pub last_sync_at: Option<u64>,
}

/// What the node measured about its network: the round trip to each relay
/// and whether direct connections look easy. Shown on this machine only;
/// none of it goes to the control server.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkSummary {
    pub relays: Vec<RelayLatency>,
    /// UDP over IPv4 / IPv6 reached a relay.
    pub udp_v4: bool,
    pub udp_v6: bool,
    /// The public address seen differs per destination (a NAT that makes
    /// direct connections hard); `None` when not measured.
    pub mapping_varies: Option<bool>,
    pub measured_at: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RelayLatency {
    pub url: String,
    pub rtt_ms: u32,
}

impl NetworkSummary {
    fn from_report(report: &iroh::unstable_net_report::NetReport, now: u64) -> Self {
        let mut best: std::collections::BTreeMap<String, Duration> = Default::default();
        for (_, url, latency) in report.relay_latency.iter() {
            let entry = best.entry(url.to_string()).or_insert(latency);
            *entry = (*entry).min(latency);
        }
        Self {
            relays: best
                .into_iter()
                .map(|(url, latency)| RelayLatency {
                    url,
                    rtt_ms: u32::try_from(latency.as_millis()).unwrap_or(u32::MAX),
                })
                .collect(),
            udp_v4: report.udp_v4,
            udp_v6: report.udp_v6,
            mapping_varies: report.mapping_varies_by_dest(),
            measured_at: Some(now),
        }
    }
}

type Refusal = (RefusalCode, String);

/// What a device certificate allows, on a locked node.
#[derive(Debug, Clone)]
struct Certified {
    services: ServiceScope,
    expires_at: Option<u64>,
}

struct Tunnel {
    client: EndpointKey,
    connection: Connection,
    claims: Mutex<GrantClaims>,
    /// The certificates the client presented, checked again when the lock
    /// changes.
    certificates: Vec<String>,
    /// `Some` on a locked node: what the client's certificate allows.
    certified: Mutex<Option<Certified>>,
    opened: Instant,
    /// Cancelled to cut the data streams (not the tunnel) when a tunnel
    /// without relay allowance has lost its direct path.
    data: Mutex<CancellationToken>,
}

impl Tunnel {
    fn claims(&self) -> GrantClaims {
        self.claims
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn certified(&self) -> Option<Certified> {
        self.certified
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn data_token(&self) -> CancellationToken {
        self.data
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn cut_data(&self) {
        let mut data = self.data.lock().unwrap_or_else(PoisonError::into_inner);
        data.cancel();
        *data = CancellationToken::new();
    }

    fn close(&self, code: u32, reason: &str) {
        self.connection
            .close(VarInt::from_u32(code), reason.as_bytes());
    }
}

/// The services offered now. Replaced as a whole when they change; every
/// service has a token that cuts its streams when it is removed or pointed
/// elsewhere.
#[derive(Default)]
struct ServiceTable {
    services: HashMap<String, (ServiceConfig, CancellationToken)>,
    infos: Vec<ServiceInfo>,
}

impl ServiceTable {
    /// The new table, keeping the tokens of services whose target stays.
    fn next(&self, services: Vec<ServiceConfig>) -> Self {
        let infos = services.iter().map(ServiceConfig::info).collect();
        let services = services
            .into_iter()
            .map(|service| {
                let token = match self.services.get(&service.id) {
                    Some((old, token)) if old.target == service.target => token.clone(),
                    _ => CancellationToken::new(),
                };
                (service.id.clone(), (service, token))
            })
            .collect();
        Self { services, infos }
    }
}

struct Shared {
    key: EndpointKey,
    credentials: NodeCredentials,
    services: RwLock<Arc<ServiceTable>>,
    options: NodeOptions,
    revoked: Mutex<HashMap<EndpointKey, u64>>,
    cursor: AtomicU64,
    /// Control server time minus local time, in seconds.
    clock_offset: AtomicI64,
    suspended: AtomicBool,
    meter: meter::Meter,
    tunnels: Mutex<HashMap<usize, Arc<Tunnel>>>,
    sync_requested: Notify,
    network_refresh_requested: Notify,
    last_network_refresh: Mutex<Option<Instant>>,
    status: watch::Sender<NodeStatus>,
    lock: Mutex<LockState>,
    lock_file: Option<PathBuf>,
    /// Tells tunnels the lock changed (its generation).
    lock_changed: watch::Sender<u64>,
    network: Mutex<NetworkSummary>,
    /// Ports of this node's own management page: a service may not point
    /// there, so the page is never reachable through a tunnel.
    guarded_ports: RwLock<Vec<u16>>,
    /// This machine's addresses, and when they were looked up.
    own_ips: Mutex<(Vec<std::net::IpAddr>, Option<Instant>)>,
}

impl Shared {
    fn now(&self) -> u64 {
        unix_now()
            .checked_add_signed(self.clock_offset.load(Ordering::Relaxed))
            .unwrap_or(0)
    }

    /// Asks the endpoint to re-probe STUN/relay paths (for example after an
    /// upstream router PPPoE re-dial or a failed direct-path attempt),
    /// throttled so repeated refusals cannot amplify probes.
    fn request_network_refresh(&self) {
        let mut last = self
            .last_network_refresh
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let now = Instant::now();
        if last.is_some_and(|prev| now.duration_since(prev) < NETWORK_REFRESH_COOLDOWN) {
            return;
        }
        *last = Some(now);
        self.network_refresh_requested.notify_one();
    }

    fn set_clock(&self, server_time: u64) {
        let offset = i128::from(server_time) - i128::from(unix_now());
        let offset = i64::try_from(offset).unwrap_or(0);
        let previous = self.clock_offset.swap(offset, Ordering::Relaxed);
        if offset.abs() > 30 && previous.abs() <= 30 {
            warn!(
                offset,
                "this machine's clock is off; using the control server's time"
            );
        }
    }

    fn is_revoked(&self, claims: &GrantClaims) -> bool {
        self.revoked
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&claims.client)
            .is_some_and(|revoked_at| claims.iat <= *revoked_at)
    }

    /// Verifies a grant presented by `client` (the authenticated QUIC peer).
    fn admit(&self, token: &str, client: &EndpointKey) -> Result<GrantClaims, Refusal> {
        let invalid = |error: GrantError| (RefusalCode::InvalidGrant, error.to_string());
        let claims = verify_grant(token, &self.credentials.server_key).map_err(invalid)?;
        claims.check_time(self.now()).map_err(|error| match error {
            GrantError::Expired => (RefusalCode::Expired, error.to_string()),
            other => invalid(other),
        })?;
        claims
            .check_binding(&self.key, &self.credentials.device_id, client)
            .map_err(invalid)?;
        if claims.owner != self.credentials.owner_id {
            return Err((
                RefusalCode::InvalidGrant,
                "the grant names another owner".to_owned(),
            ));
        }
        if self.is_revoked(&claims) {
            return Err((RefusalCode::Revoked, "access was withdrawn".to_owned()));
        }
        Ok(claims)
    }

    /// On a locked node, finds a certificate from the owner for `client`.
    fn certify(
        &self,
        client: &EndpointKey,
        tokens: &[String],
    ) -> Result<Option<Certified>, Refusal> {
        let keys = self.lock_state().keys;
        if keys.is_empty() {
            return Ok(None);
        }
        let refused = |message: String| (RefusalCode::NotCertified, message);
        if self.options.lock.revoked_devices.contains(client) {
            return Err(refused("this device was revoked on this node".into()));
        }
        let mut last = "this node is locked; present a certificate from its owner".to_owned();
        for token in tokens.iter().take(MAX_CERTIFICATES) {
            let checked = verify_certificate(token, &keys)
                // The local clock, not the control server's: the lock must
                // hold even when the control server lies about the time.
                .and_then(|cert| cert.check(client, &self.key, unix_now()).map(|()| cert));
            match checked {
                Ok(cert) => {
                    return Ok(Some(Certified {
                        services: cert.services,
                        expires_at: cert.expires_at,
                    }));
                }
                Err(error) => last = error.to_string(),
            }
        }
        Err(refused(last))
    }

    /// Re-checks the tunnel's grant (and certificate) for a new stream to `service`.
    fn check_open(
        &self,
        claims: &GrantClaims,
        certified: Option<&Certified>,
        service: &str,
    ) -> Result<(String, CancellationToken), Refusal> {
        claims
            .check_time(self.now())
            .map_err(|error| (RefusalCode::Expired, error.to_string()))?;
        if self.is_revoked(claims) {
            return Err((RefusalCode::Revoked, "access was withdrawn".to_owned()));
        }
        if let Some(certified) = certified {
            if certified.expires_at.is_some_and(|at| unix_now() >= at) {
                return Err((
                    RefusalCode::NotCertified,
                    "the certificate expired".to_owned(),
                ));
            }
            if !certified.services.allows(service) {
                return Err((
                    RefusalCode::ServiceNotGranted,
                    "the owner's certificate does not cover this service".to_owned(),
                ));
            }
        }
        // Scope first, so a narrow share cannot probe which other services exist.
        if !claims.services.allows(service) {
            return Err((
                RefusalCode::ServiceNotGranted,
                "this service is not shared with you".to_owned(),
            ));
        }
        self.service_table()
            .services
            .get(service)
            .map(|(config, token)| (config.target.clone(), token.clone()))
            .ok_or_else(|| {
                (
                    RefusalCode::UnknownService,
                    "this node offers no such service".to_owned(),
                )
            })
    }

    /// Whether `target` resolves to this node's own management page.
    async fn targets_management(&self, target: &str) -> bool {
        let ports = self
            .guarded_ports
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        if ports.is_empty() {
            return false;
        }
        let Ok(Ok(addrs)) = timeout(
            self.options.connect_timeout,
            tokio::net::lookup_host(target.to_owned()),
        )
        .await
        else {
            return false;
        };
        let own = {
            let mut cached = self.own_ips.lock().unwrap_or_else(PoisonError::into_inner);
            if cached
                .1
                .is_none_or(|at| at.elapsed() > Duration::from_secs(60))
            {
                *cached = (crate::netinfo::primary_ips(), Some(Instant::now()));
            }
            cached.0.clone()
        };
        addrs.into_iter().any(|addr| {
            ports.contains(&addr.port()) && crate::netinfo::is_this_machine(addr.ip(), &own)
        })
    }

    fn service_table(&self) -> Arc<ServiceTable> {
        self.services
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Replaces the services. Streams to a removed service, or to one that
    /// now points elsewhere, end; the control server hears at once.
    fn set_services(&self, services: Vec<ServiceConfig>) -> anyhow::Result<()> {
        validate_services(&services)?;
        let old = {
            let mut current = self
                .services
                .write()
                .unwrap_or_else(PoisonError::into_inner);
            let next = Arc::new(current.next(services));
            std::mem::replace(&mut *current, next)
        };
        let current = self.service_table();
        for (id, (config, token)) in &old.services {
            let kept = current
                .services
                .get(id)
                .is_some_and(|(new, _)| new.target == config.target);
            if !kept {
                token.cancel();
            }
        }
        info!(services = current.infos.len(), "services changed");
        self.sync_requested.notify_one();
        Ok(())
    }

    /// Whether the tunnel's grant still holds (time and revocations).
    fn check_grant(&self, claims: &GrantClaims) -> Result<(), Refusal> {
        claims
            .check_time(self.now())
            .map_err(|error| (RefusalCode::Expired, error.to_string()))?;
        if self.is_revoked(claims) {
            return Err((RefusalCode::Revoked, "access was withdrawn".to_owned()));
        }
        Ok(())
    }

    fn lock_state(&self) -> LockState {
        self.lock
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn lock_frame(state: &LockState) -> NodeFrame {
        NodeFrame::LockState {
            keys: state.keys.clone(),
            generation: state.generation,
            first_lock_until: state.first_lock_open(unix_now()),
        }
    }

    /// Stores a new lock state (file first, then memory). The caller holds
    /// the state's lock.
    fn store_lock(&self, current: &mut LockState, next: LockState) -> Result<(), Refusal> {
        if let Some(path) = &self.lock_file
            && let Err(error) = next.save(path)
        {
            error!(%error, "cannot save the node lock");
            return Err((
                RefusalCode::Protocol,
                "the node could not save its lock".to_owned(),
            ));
        }
        *current = next;
        Ok(())
    }

    /// The first lock, over a tunnel: only on an unlocked node, only from the
    /// owner's device, only within the window after enrolling with a code.
    fn first_lock(
        &self,
        claims: &GrantClaims,
        keys: Vec<EndpointKey>,
    ) -> Result<NodeFrame, Refusal> {
        let mut current = self.lock.lock().unwrap_or_else(PoisonError::into_inner);
        if current.is_locked() {
            return Err((
                RefusalCode::AlreadyLocked,
                "this node is locked already; change the lock with a request signed by one of \
                 its lock keys"
                    .to_owned(),
            ));
        }
        let owner = claims.is_owner
            && claims.user == claims.owner
            && claims.owner == self.credentials.owner_id;
        if !owner {
            return Err((
                RefusalCode::NotOwner,
                "only the node's owner can lock it".to_owned(),
            ));
        }
        if current.first_lock_open(unix_now()).is_none() {
            return Err((
                RefusalCode::FirstLockClosed,
                "this node no longer takes its first lock over a tunnel; lock it on the node \
                 itself (palveni-node lock set, or [lock] keys in node.toml)"
                    .to_owned(),
            ));
        }
        let keys = normalize_keys(keys);
        check_key_count(&keys).map_err(|error| (RefusalCode::Protocol, error.to_string()))?;
        let mut next = current.clone();
        next.first_lock(keys);
        self.store_lock(&mut current, next)?;
        info!(
            keys = current.keys.len(),
            generation = current.generation,
            "node lock set by the owner's device"
        );
        Ok(Self::lock_frame(&current))
    }

    /// A change signed by a current lock key.
    fn change_lock(&self, token: &str) -> Result<NodeFrame, Refusal> {
        let mut current = self.lock.lock().unwrap_or_else(PoisonError::into_inner);
        let refused = |message: String| (RefusalCode::BadLockChange, message);
        if !current.is_locked() {
            return Err(refused(
                "this node is not locked; there is no lock key to sign a change".to_owned(),
            ));
        }
        let change =
            verify_lock_change(token, &current.keys).map_err(|error| refused(error.to_string()))?;
        // The node's own clock: the lock must not depend on anyone else's.
        change
            .check(&self.key, current.generation, unix_now())
            .map_err(|error| refused(error.to_string()))?;
        let mut next = current.clone();
        next.apply(&change);
        self.store_lock(&mut current, next)?;
        info!(
            keys = current.keys.len(),
            generation = current.generation,
            "node lock changed by a request signed with a lock key"
        );
        Ok(Self::lock_frame(&current))
    }

    /// Picks up a lock state changed on disk by `palveni-node lock`.
    fn reload_lock(&self) {
        let Some(path) = &self.lock_file else {
            return;
        };
        let changed = {
            let mut current = self.lock.lock().unwrap_or_else(PoisonError::into_inner);
            match LockState::load(path) {
                Ok(Some(stored)) if stored != *current => {
                    info!(
                        keys = stored.keys.len(),
                        generation = stored.generation,
                        "node lock changed on this machine"
                    );
                    *current = stored;
                    true
                }
                Ok(_) => false,
                Err(error) => {
                    warn!(%error, "cannot read the node lock; keeping the current one");
                    false
                }
            }
        };
        if changed {
            self.lock_changed();
        }
    }

    /// Checks a tunnel's certificates against the current lock, closing it
    /// when they no longer admit it.
    fn recheck(&self, tunnel: &Tunnel) {
        match self.certify(&tunnel.client, &tunnel.certificates) {
            Ok(certified) => {
                *tunnel
                    .certified
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner) = certified;
            }
            Err((_, message)) => {
                info!(client = %tunnel.client, "the node lock changed, closing the tunnel");
                tunnel.close(
                    close::LOCK_CHANGED,
                    &format!("the node lock changed: {message}"),
                );
            }
        }
    }

    /// After the lock changed: every tunnel must still be admitted by it.
    fn lock_changed(&self) {
        let state = self.lock_state();
        for tunnel in self.tunnel_list() {
            self.recheck(&tunnel);
        }
        self.lock_changed.send_replace(state.generation);
        self.sync_requested.notify_one();
        self.update_status(|status| {
            status.locked = state.is_locked();
            status.lock_generation = state.generation;
        });
    }

    fn apply_revocations(&self, revocations: &[Revocation]) {
        if revocations.is_empty() {
            return;
        }
        {
            let mut revoked = self.revoked.lock().unwrap_or_else(PoisonError::into_inner);
            for revocation in revocations {
                let at = revoked.entry(revocation.client).or_insert(0);
                *at = (*at).max(revocation.revoked_at);
            }
            // Grants older than this cannot verify any more.
            let horizon = self
                .now()
                .saturating_sub(2 * (MAX_GRANT_LIFETIME_SECS + CLOCK_SKEW_SECS));
            revoked.retain(|_, at| *at >= horizon);
        }
        for tunnel in self.tunnel_list() {
            if self.is_revoked(&tunnel.claims()) {
                info!(client = %tunnel.client, "access withdrawn, closing the tunnel");
                tunnel.close(close::REVOKED, "access was withdrawn");
            }
        }
    }

    fn tunnel_list(&self) -> Vec<Arc<Tunnel>> {
        self.tunnels
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .values()
            .cloned()
            .collect()
    }

    fn tunnel_count(&self) -> usize {
        self.tunnels
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .len()
    }

    fn update_status(&self, change: impl FnOnce(&mut NodeStatus)) {
        let tunnels = self.tunnel_count();
        self.status.send_modify(|status| {
            change(status);
            status.tunnels = tunnels;
        });
    }

    fn register(&self, tunnel: Arc<Tunnel>) {
        self.tunnels
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(tunnel.connection.stable_id(), tunnel);
        self.update_status(|_| {});
    }

    fn unregister(&self, id: usize) {
        self.tunnels
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&id);
        self.update_status(|_| {});
    }

    fn suspend(&self) {
        if !self.suspended.swap(true, Ordering::SeqCst) {
            error!(
                "the control server no longer accepts this node: it was removed, or its owner \
                 was disabled. Closing every tunnel. If the node was removed, enroll it again."
            );
        }
        for tunnel in self.tunnel_list() {
            tunnel.close(close::UNENROLLED, "this node is no longer enrolled");
        }
        self.update_status(|status| status.suspended = true);
    }

    fn resume(&self) {
        if self.suspended.swap(false, Ordering::SeqCst) {
            info!("the control server accepts this node again");
        }
        self.update_status(|status| status.suspended = false);
    }

    async fn sync(
        &self,
        control: &ControlClient,
        addr: DialInfo,
    ) -> Result<NodeSyncReply, ControlError> {
        let request = NodeSync {
            addr,
            services: self.service_table().infos.clone(),
            revocation_cursor: self.cursor.load(Ordering::SeqCst),
            relay_usage: Some(self.meter.usage()),
            lock_keys: Some(self.lock_state().keys),
        };
        let reply = control.sync(&self.credentials.token, &request).await?;
        self.meter.apply(reply.relay_quota);
        self.set_clock(reply.server_time);
        self.apply_revocations(&reply.revocations);
        self.cursor.store(reply.revocation_cursor, Ordering::SeqCst);
        self.resume();
        Ok(reply)
    }
}

/// A running node.
pub struct Node {
    shared: Arc<Shared>,
    cancel: CancellationToken,
    task: JoinHandle<()>,
    status: watch::Receiver<NodeStatus>,
}

impl Node {
    /// Starts the node with credentials from enrollment.
    pub fn start(
        identity: SecretIdentity,
        control_url: &str,
        credentials: NodeCredentials,
        services: Vec<ServiceConfig>,
        options: NodeOptions,
    ) -> anyhow::Result<Self> {
        if credentials.device_id.is_empty() || !credentials.token.starts_with("pcn_") {
            anyhow::bail!("the node credentials are incomplete; enroll again");
        }
        let control = ControlClient::new(control_url)?;
        let stored = match &options.lock_file {
            Some(path) => LockState::load(path)?,
            None => None,
        };
        let (lock, reconciled) = LockState::reconcile(
            stored,
            &options.lock.keys,
            &options.initial_lock_keys,
            options.first_lock_until,
        )?;
        if reconciled != Reconciled::Unchanged
            && let Some(path) = &options.lock_file
        {
            lock.save(path)?;
        }
        match (reconciled, lock.is_locked()) {
            (Reconciled::ConfigChanged, _) => info!(
                keys = lock.keys.len(),
                "node.toml lists other lock keys than before; they replace the node lock"
            ),
            (_, true) => info!(
                keys = lock.keys.len(),
                "node lock on: only devices certified by the owner's lock keys get in"
            ),
            (_, false) => {
                if let Some(until) = lock.first_lock_open(unix_now()) {
                    info!(
                        minutes = until.saturating_sub(unix_now()) / 60,
                        "node lock off; the owner's app can lock this node in the next minutes"
                    );
                }
            }
        }
        if !options.initial_lock_keys.is_empty() && reconciled == Reconciled::Unchanged {
            info!("PALVENI_NODE_LOCK_KEYS is read at the first start only; the stored lock stands");
        }
        let (status_tx, status) = watch::channel(NodeStatus {
            locked: lock.is_locked(),
            lock_generation: lock.generation,
            ..NodeStatus::default()
        });
        let (lock_changed, _) = watch::channel(lock.generation);
        let lock_file = options.lock_file.clone();
        let shared = Arc::new(Shared {
            key: identity.public(),
            services: RwLock::new(Arc::new(ServiceTable::default().next(services))),
            credentials,
            options,
            revoked: Mutex::new(HashMap::new()),
            cursor: AtomicU64::new(0),
            clock_offset: AtomicI64::new(0),
            suspended: AtomicBool::new(false),
            meter: meter::Meter::default(),
            tunnels: Mutex::new(HashMap::new()),
            sync_requested: Notify::new(),
            network_refresh_requested: Notify::new(),
            last_network_refresh: Mutex::new(None),
            status: status_tx,
            lock: Mutex::new(lock),
            lock_file,
            lock_changed,
            network: Mutex::new(NetworkSummary::default()),
            guarded_ports: RwLock::new(Vec::new()),
            own_ips: Mutex::new((Vec::new(), None)),
        });
        let cancel = CancellationToken::new();
        let task = tokio::spawn(run(shared.clone(), control, identity, cancel.clone()));
        Ok(Self {
            shared,
            cancel,
            task,
            status,
        })
    }

    pub fn endpoint_key(&self) -> EndpointKey {
        self.shared.key
    }

    pub fn status(&self) -> NodeStatus {
        self.status.borrow().clone()
    }

    /// Waits until the status satisfies `condition`.
    pub async fn wait_for(&self, condition: impl Fn(&NodeStatus) -> bool) -> NodeStatus {
        let mut status = self.status.clone();
        match status.wait_for(|current| condition(current)).await {
            Ok(current) => current.clone(),
            Err(_) => self.status(),
        }
    }

    /// Replaces the services this node offers, without a restart: new
    /// streams see the change at once, streams to a removed (or retargeted)
    /// service end, and the control server hears about it right away.
    pub fn set_services(&self, services: Vec<ServiceConfig>) -> anyhow::Result<()> {
        self.shared.set_services(services)
    }

    /// The round trips to the relays and what they say about direct paths.
    pub fn network(&self) -> NetworkSummary {
        self.shared
            .network
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// The ports of this node's management page on this machine; services
    /// pointing there are refused, so the page never answers a tunnel.
    pub fn guard_ports(&self, ports: Vec<u16>) {
        *self
            .shared
            .guarded_ports
            .write()
            .unwrap_or_else(PoisonError::into_inner) = ports;
    }

    /// Asks for a sync with the control server now.
    pub fn sync_now(&self) {
        self.shared.sync_requested.notify_one();
    }

    /// Tells the running endpoint that the host's network or power state
    /// changed (for example Wi-Fi reconnect or leaving Android Doze), forcing
    /// an immediate STUN/relay refresh and control-server sync.
    pub fn notify_network_changed(&self) {
        *self
            .shared
            .last_network_refresh
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(Instant::now());
        self.shared.network_refresh_requested.notify_one();
        self.shared.sync_requested.notify_one();
    }

    pub async fn shutdown(self) {
        self.cancel.cancel();
        let _ = self.task.await;
    }
}

/// How long a starting node waits for its home relay before it syncs
/// anyway (without one, apps cannot reach it until it has a relay).
const HOME_RELAY_WAIT: Duration = Duration::from_secs(10);
const NETWORK_REFRESH_COOLDOWN: Duration = Duration::from_secs(60);
const IDLE_NET_REPORT_REFRESH: Duration = Duration::from_secs(600);

fn connected_relay(endpoint: &Endpoint) -> Option<String> {
    endpoint
        .home_relay_status()
        .get()
        .into_iter()
        .find(|status| status.is_connected())
        .map(|status| status.url().to_string())
}

/// Publish only connected homes. IP addresses stay inside the encrypted tunnel.
fn dial_info(endpoint: &Endpoint, standby: Option<&Endpoint>) -> DialInfo {
    let first = connected_relay(endpoint);
    let second = standby
        .and_then(connected_relay)
        .filter(|url| Some(url) != first.as_ref());
    let (relay_url, backup_relay_url) = if first.is_some() {
        (first, second)
    } else {
        (second, None)
    };
    DialInfo {
        relay_url,
        backup_relay_url,
        direct_addrs: Vec::new(),
    }
}

/// iroh keeps a single home per endpoint. Use an ephemeral UDP port for
/// the second home, keeping the device key, bind restrictions and quotas.
async fn bind_standby(
    shared: &Shared,
    identity: &SecretIdentity,
    others: &[String],
) -> Option<Endpoint> {
    let opts = &shared.options;
    if others.is_empty() {
        return None;
    }
    match bind(
        identity,
        &parse_relays(others),
        0,
        &opts.bind,
        &opts.dns_servers,
    )
    .await
    {
        Ok(ep) => Some(ep),
        Err(error) => {
            warn!(%error, "cannot open standby endpoint");
            None
        }
    }
}

fn other_relays(primary: &Endpoint, entries: &[String]) -> Vec<String> {
    let selected = primary.home_relay_status().get();
    let Some(home) = selected.first() else {
        return Vec::new();
    };
    let url = home.url().to_string();
    entries
        .iter()
        .filter(|entry| **entry != url)
        .cloned()
        .collect()
}

fn parse_relays(urls: &[String]) -> Vec<RelayUrl> {
    urls.iter()
        .filter_map(|url| match url.parse::<RelayUrl>() {
            Ok(url) => Some(url),
            Err(error) => {
                warn!(%url, %error, "ignoring an invalid relay URL");
                None
            }
        })
        .collect()
}

const MAX_CONCURRENT_BIDI_STREAMS: u32 = 128;
const STREAM_RECEIVE_WINDOW_BYTES: u32 = 8 << 20;
const CONNECTION_RECEIVE_WINDOW_BYTES: u32 = 32 << 20;
const CONNECTION_SEND_WINDOW_BYTES: u64 = 32 << 20;
/// Sized to match 64 KiB UDP GSO send batches so one poll fills a batch.
const STREAM_COPY_BUFFER_BYTES: usize = 64 * 1024;

fn base_endpoint_builder(
    identity: &SecretIdentity,
    relays: &[RelayUrl],
    dns_servers: &[std::net::IpAddr],
) -> iroh::endpoint::Builder {
    let mut builder = Endpoint::builder(presets::Minimal)
        .secret_key(SecretKey::from_bytes(&identity.secret_bytes()))
        .alpns(vec![wire::ALPN.to_vec()])
        .transport_config(
            iroh::endpoint::QuicTransportConfig::builder()
                // Tunnels use bidirectional streams only.
                .max_concurrent_uni_streams(VarInt::from_u32(0))
                .max_concurrent_bidi_streams(VarInt::from_u32(MAX_CONCURRENT_BIDI_STREAMS))
                .stream_receive_window(VarInt::from_u32(STREAM_RECEIVE_WINDOW_BYTES))
                .receive_window(VarInt::from_u32(CONNECTION_RECEIVE_WINDOW_BYTES))
                .send_window(CONNECTION_SEND_WINDOW_BYTES)
                .build(),
        )
        .relay_mode(if relays.is_empty() {
            RelayMode::Disabled
        } else {
            RelayMode::custom(relays.iter().cloned())
        });
    if !dns_servers.is_empty() {
        let mut dns_builder = iroh::dns::DnsResolver::builder();
        for &ip in dns_servers {
            dns_builder = dns_builder.add_nameserver_config(iroh::dns::NameserverConfig::udp(ip));
        }
        builder = builder.dns_resolver(dns_builder.build());
    }
    builder
}

fn apply_bind_targets(
    mut builder: iroh::endpoint::Builder,
    targets: &[crate::netinfo::BindTarget],
    port: u16,
) -> anyhow::Result<iroh::endpoint::Builder> {
    builder = builder.clear_ip_transports();
    for target in targets {
        let opts = iroh::endpoint::BindOpts::default()
            .set_prefix_len(target.prefix_len)
            .set_is_default_route(target.is_default_route)
            .set_is_required(target.is_required);
        builder = builder.bind_addr_with_opts(std::net::SocketAddr::new(target.ip, port), opts)?;
    }
    Ok(builder)
}

fn apply_wildcard_port(
    builder: iroh::endpoint::Builder,
    port: u16,
) -> anyhow::Result<iroh::endpoint::Builder> {
    if port == 0 {
        return Ok(builder);
    }
    // IPv6 is optional: plenty of home networks still have none.
    Ok(builder
        .clear_ip_transports()
        .bind_addr(std::net::SocketAddr::from(([0, 0, 0, 0], port)))?
        .bind_addr_with_opts(
            std::net::SocketAddr::from((std::net::Ipv6Addr::UNSPECIFIED, port)),
            iroh::endpoint::BindOpts::default().set_is_required(false),
        )?)
}

async fn bind(
    identity: &SecretIdentity,
    relays: &[RelayUrl],
    port: u16,
    explicit_bind: &[std::net::IpAddr],
    dns_servers: &[std::net::IpAddr],
) -> anyhow::Result<Endpoint> {
    if !explicit_bind.is_empty() {
        let primary = crate::netinfo::primary_ips();
        let targets = crate::netinfo::explicit_bind_targets(explicit_bind, &primary);
        anyhow::ensure!(!targets.is_empty(), "no usable bind addresses configured");
        let builder = apply_bind_targets(
            base_endpoint_builder(identity, relays, dns_servers),
            &targets,
            port,
        )?;
        return Ok(builder.bind().await?);
    }

    if let Some((targets, skipped_virtual)) = crate::netinfo::auto_bind_targets() {
        info!(
            selected = targets.len(),
            skipped_virtual,
            "binding non-virtual host interfaces to keep direct candidates within QNT limits"
        );
        match apply_bind_targets(
            base_endpoint_builder(identity, relays, dns_servers),
            &targets,
            port,
        ) {
            Ok(builder) => match builder.bind().await {
                Ok(endpoint) => return Ok(endpoint),
                Err(error) => warn!(
                    %error,
                    "filtered interface bind failed, falling back to wildcard socket"
                ),
            },
            Err(error) => warn!(
                %error,
                "filtered interface configuration rejected, falling back to wildcard socket"
            ),
        }
    }

    let builder = apply_wildcard_port(base_endpoint_builder(identity, relays, dns_servers), port)?;
    Ok(builder.bind().await?)
}

enum Outcome {
    Shutdown,
    Rebind(Vec<String>),
}

async fn run(
    shared: Arc<Shared>,
    control: ControlClient,
    identity: SecretIdentity,
    cancel: CancellationToken,
) {
    // Learn the relays (and pending revocations) before listening.
    let mut backoff = Duration::from_secs(1);
    let mut relays = loop {
        match shared.sync(&control, DialInfo::default()).await {
            // Fetch every pending revocation before accepting a tunnel.
            Ok(reply) if reply.more => continue,
            Ok(reply) => break reply.relays,
            Err(ControlError::Unauthorized) => {
                shared.suspend();
                backoff = shared.options.suspended_retry;
            }
            Err(error) => warn!(%error, "cannot reach the control server, retrying"),
        }
        tokio::select! {
            () = cancel.cancelled() => return,
            () = sleep(backoff) => {}
        }
        backoff = (backoff * 2).min(Duration::from_secs(60));
    };
    loop {
        let endpoint = match bind(
            &identity,
            &parse_relays(&relays),
            shared.options.port,
            &shared.options.bind,
            &shared.options.dns_servers,
        )
        .await
        {
            Ok(endpoint) => endpoint,
            Err(error) => {
                error!(%error, "cannot open the network endpoint, retrying");
                tokio::select! {
                    () = cancel.cancelled() => return,
                    () = sleep(Duration::from_secs(5)) => continue,
                }
            }
        };
        info!(
            node = %shared.key,
            owner = %shared.credentials.owner_name,
            relays = relays.len(),
            "node listening"
        );
        let outcome = serve(
            &shared,
            &control,
            &identity,
            &endpoint,
            relays.clone(),
            &cancel,
        )
        .await;
        for tunnel in shared.tunnel_list() {
            tunnel.close(close::SHUTDOWN, "the node is restarting");
        }
        endpoint.close().await;
        match outcome {
            Outcome::Shutdown => {
                if shared.meter.usage().bytes != 0 {
                    let _ = timeout(
                        Duration::from_secs(2),
                        shared.sync(&control, DialInfo::default()),
                    )
                    .await;
                }
                return;
            }
            Outcome::Rebind(wanted) => relays = wanted,
        }
    }
}

async fn serve(
    shared: &Arc<Shared>,
    control: &ControlClient,
    identity: &SecretIdentity,
    endpoint: &Endpoint,
    mut relays: Vec<String>,
    cancel: &CancellationToken,
) -> Outcome {
    let mut standby: Option<Endpoint> = None;
    let mut standby_entries = Vec::new();
    let (standby_tx, standby_rx) = watch::channel(None);
    let mut standby_watch = standby.as_ref().map(Endpoint::home_relay_status);
    let mut enabled = false;
    let accepting = cancel.child_token();
    let acceptor = tokio::spawn(accept_loop(
        shared.clone(),
        endpoint.clone(),
        standby_rx,
        accepting.clone(),
    ));
    let _stop_acceptor = accepting.clone().drop_guard();
    let mut addr_watch = endpoint.home_relay_status();
    let mut reports = endpoint.net_report();
    // Until the home relay is known the node has nothing an app could dial,
    // so the first sync waits for it (briefly): a node reported online
    // without a relay would only fail the apps that try it right away.
    let mut next_sync = if relays.is_empty() || connected_relay(endpoint).is_some() {
        Instant::now()
    } else {
        Instant::now() + HOME_RELAY_WAIT
    };
    let mut published: Option<DialInfo> = None;
    let mut sync_failed = false;
    let mut last_report_at = Instant::now();
    let outcome = loop {
        tokio::select! {
            () = cancel.cancelled() => break Outcome::Shutdown,
            () = sleep_until(next_sync) => {
                shared.reload_lock();
                let addr = dial_info(endpoint, standby.as_ref());
                let home_relay = addr.relay_url.clone();
                match shared.sync(control, addr.clone()).await {
                    Ok(reply) => {
                        if std::mem::take(&mut sync_failed)
                            || (!relays.is_empty()
                                && shared.tunnel_count() == 0
                                && last_report_at.elapsed() >= IDLE_NET_REPORT_REFRESH)
                        {
                            shared.request_network_refresh();
                        }
                        published = Some(addr);
                        enabled = reply.allow_backup_relay;
                        if reply.relays.is_empty() != relays.is_empty() {
                            break Outcome::Rebind(reply.relays);
                        }
                        apply_relays(endpoint, &relays, &reply.relays).await;
                        relays = reply.relays;
                        if enabled && standby.is_none() {
                            let candidates = other_relays(endpoint, &relays);
                            if let Some(ep) = bind_standby(shared, identity, &candidates).await {
                                standby_entries = candidates;
                                standby_watch = Some(ep.home_relay_status());
                                standby_tx.send_replace(Some(ep.clone()));
                                standby = Some(ep);
                            }
                        }
                        let current = relays.clone();
                        let synced_at = unix_now();
                        shared.update_status(|status| {
                            status.synced = true;
                            status.relays = current;
                            status.home_relay = home_relay;
                            status.last_sync_at = Some(synced_at);
                        });
                        next_sync = if reply.more {
                            Instant::now()
                        } else {
                            Instant::now() + shared.options.sync_every
                        };
                    }
                    Err(ControlError::Unauthorized) => {
                        shared.suspend();
                        next_sync = Instant::now() + shared.options.suspended_retry;
                    }
                    Err(error) => {
                        sync_failed = true;
                        warn!(%error, "sync with the control server failed");
                        next_sync = Instant::now()
                            + shared.options.sync_every.min(Duration::from_secs(10));
                    }
                }
            }
            changed = addr_watch.updated() => {
                if changed.is_err() {
                    break Outcome::Shutdown;
                }
                if published.as_ref() != Some(&dial_info(endpoint, standby.as_ref())) {
                    next_sync = next_sync.min(Instant::now() + Duration::from_secs(1));
                }
            }
            () = async {
                if let Some(watch) = standby_watch.as_mut() {
                    let _ = watch.updated().await;
                } else { std::future::pending::<()>().await; }
            } => {
                if published.as_ref() != Some(&dial_info(endpoint, standby.as_ref())) {
                    next_sync = next_sync.min(Instant::now() + Duration::from_secs(1));
                }
            }
            () = shared.sync_requested.notified() => next_sync = Instant::now(),
            () = shared.network_refresh_requested.notified() => {
                last_report_at = Instant::now();
                control.network_changed();
                if let Some(ep) = &standby { ep.network_change().await; }
                endpoint.network_change().await;
            }
            changed = reports.updated() => {
                match changed {
                    Ok(Some(report)) => {
                        last_report_at = Instant::now();
                        *shared.network.lock().unwrap_or_else(PoisonError::into_inner) =
                            NetworkSummary::from_report(&report, unix_now());
                    }
                    Ok(None) => {}
                    Err(_) => break Outcome::Shutdown,
                }
            }
        }
        if let Some(ep) = &standby {
            // Never compete with the primary for the same key on one relay.
            // Removing a relay leaves already established direct streams intact.
            let wanted = if !enabled {
                Vec::new()
            } else if endpoint.home_relay_status().get().is_empty() {
                standby_entries
                    .iter()
                    .filter(|url| relays.contains(url))
                    .cloned()
                    .collect()
            } else {
                other_relays(endpoint, &relays)
            };
            if wanted != standby_entries {
                apply_relays(ep, &standby_entries, &wanted).await;
                standby_entries = wanted;
            }
        }
    };
    accepting.cancel();
    let _ = acceptor.await;
    if let Some(ep) = standby {
        ep.close().await;
    }
    outcome
}

async fn apply_relays(endpoint: &Endpoint, current: &[String], wanted: &[String]) {
    let current: HashSet<&String> = current.iter().collect();
    let wanted_set: HashSet<&String> = wanted.iter().collect();
    for url in parse_relays(
        &wanted
            .iter()
            .filter(|url| !current.contains(url))
            .cloned()
            .collect::<Vec<_>>(),
    ) {
        info!(%url, "relay added");
        endpoint
            .insert_relay(url.clone(), Arc::new(RelayConfig::from(url)))
            .await;
    }
    for url in parse_relays(
        &current
            .iter()
            .filter(|url| !wanted_set.contains(*url))
            .map(|url| (*url).clone())
            .collect::<Vec<_>>(),
    ) {
        info!(%url, "relay removed");
        endpoint.remove_relay(&url).await;
    }
}

/// Counts a handshake in progress against its source until dropped.
struct PendingSource {
    sources: Arc<Mutex<HashMap<String, usize>>>,
    key: String,
}

impl Drop for PendingSource {
    fn drop(&mut self) {
        let mut sources = self.sources.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(count) = sources.get_mut(&self.key) {
            *count = count.saturating_sub(1);
            if *count == 0 {
                sources.remove(&self.key);
            }
        }
    }
}

fn source_key(incoming: &Incoming) -> String {
    match incoming.remote_addr() {
        iroh::endpoint::IncomingAddr::Ip(addr) => addr.ip().to_string(),
        iroh::endpoint::IncomingAddr::Relay { endpoint_id, .. } => format!("relay:{endpoint_id}"),
        other => format!("{other:?}"),
    }
}

async fn accept_loop(
    shared: Arc<Shared>,
    endpoint: Endpoint,
    mut standby: watch::Receiver<Option<Endpoint>>,
    cancel: CancellationToken,
) {
    let handshakes = Arc::new(Semaphore::new(shared.options.max_pending_handshakes));
    let sources: Arc<Mutex<HashMap<String, usize>>> = Arc::default();
    let streams = Arc::new(Semaphore::new(shared.options.max_streams));
    loop {
        let secondary = standby.borrow_and_update().clone();
        let incoming = tokio::select! {
            () = cancel.cancelled() => break,
            changed = standby.changed() => {
                if changed.is_err() { break; }
                continue;
            }
            incoming = async {
                match secondary {
                    Some(ref ep) => ep.accept().await,
                    None => std::future::pending().await,
                }
            } => match incoming {
                Some(incoming) => incoming,
                None => break,
            },
            incoming = endpoint.accept() => match incoming {
                Some(incoming) => incoming,
                None => break,
            },
        };
        if shared.suspended.load(Ordering::SeqCst)
            || shared.tunnel_count() >= shared.options.max_tunnels
        {
            incoming.refuse();
            continue;
        }
        // Unauthenticated peers can hold a handshake slot for a few seconds;
        // one source may not hold many, so it cannot lock everyone out.
        let key = source_key(&incoming);
        let source = {
            let mut pending = sources.lock().unwrap_or_else(PoisonError::into_inner);
            let count = pending.entry(key.clone()).or_insert(0);
            if *count >= shared.options.max_pending_per_source {
                None
            } else {
                *count += 1;
                Some(PendingSource {
                    sources: sources.clone(),
                    key,
                })
            }
        };
        let (Some(source), Ok(permit)) = (source, handshakes.clone().try_acquire_owned()) else {
            incoming.refuse();
            continue;
        };
        tokio::spawn(handle_connection(
            shared.clone(),
            incoming,
            (permit, source),
            streams.clone(),
            cancel.child_token(),
        ));
    }
}

/// Sends a refusal on a stream, then gives it a moment to arrive.
async fn refuse_stream(send: &mut SendStream, code: RefusalCode, message: String) {
    let frame = NodeFrame::Refused { code, message };
    if wire::write_frame(send, &frame).await.is_ok() && send.finish().is_ok() {
        let _ = timeout(Duration::from_millis(500), send.stopped()).await;
    }
}

fn close_code(code: RefusalCode) -> u32 {
    match code {
        RefusalCode::Expired => close::GRANT_EXPIRED,
        RefusalCode::Revoked => close::REVOKED,
        RefusalCode::Protocol => close::PROTOCOL,
        _ => close::INVALID_GRANT,
    }
}

async fn handle_connection(
    shared: Arc<Shared>,
    incoming: Incoming,
    permit: (OwnedSemaphorePermit, PendingSource),
    streams: Arc<Semaphore>,
    cancel: CancellationToken,
) {
    let handshake = shared.options.handshake_timeout;
    let Ok(accepting) = incoming.accept() else {
        return;
    };
    let connection = match timeout(handshake, accepting).await {
        Ok(Ok(connection)) => connection,
        Ok(Err(error)) => {
            debug!(%error, "handshake failed");
            return;
        }
        Err(_) => return,
    };
    let Ok(client) = EndpointKey::from_bytes(*connection.remote_id().as_bytes()) else {
        connection.close(VarInt::from_u32(close::PROTOCOL), b"invalid key");
        return;
    };
    let hello = timeout(shared.options.hello_timeout, async {
        let (send, mut recv) = connection.accept_bi().await.ok()?;
        let frame: ClientFrame = wire::read_frame(&mut recv).await.ok()?;
        Some((send, recv, frame))
    })
    .await;
    drop(permit);
    let Ok(Some((mut send, recv, frame))) = hello else {
        connection.close(VarInt::from_u32(close::PROTOCOL), b"expected a hello");
        return;
    };
    let ClientFrame::Hello {
        grant,
        certificates,
        ..
    } = frame
    else {
        refuse_stream(&mut send, RefusalCode::Protocol, "expected a hello".into()).await;
        connection.close(VarInt::from_u32(close::PROTOCOL), b"expected a hello");
        return;
    };
    let admitted = shared
        .admit(&grant, &client)
        .and_then(|claims| Ok((claims, shared.certify(&client, &certificates)?)));
    let (claims, certified) = match admitted {
        Ok(admitted) => admitted,
        Err((code, message)) => {
            info!(%client, ?code, %message, "tunnel refused");
            refuse_stream(&mut send, code, message.clone()).await;
            connection.close(VarInt::from_u32(close_code(code)), message.as_bytes());
            return;
        }
    };
    let welcome = NodeFrame::Welcome {
        expires_at: claims.exp,
        node_time: shared.now(),
    };
    if wire::write_frame(&mut send, &welcome).await.is_err() {
        return;
    }
    info!(
        %client,
        user = %claims.user,
        relay = claims.relay,
        services = ?claims.services.ids(),
        "tunnel open"
    );
    let tunnel = Arc::new(Tunnel {
        client,
        connection: connection.clone(),
        claims: Mutex::new(claims),
        certificates: certificates.into_iter().take(MAX_CERTIFICATES).collect(),
        certified: Mutex::new(certified),
        data: Mutex::new(CancellationToken::new()),
        opened: Instant::now(),
    });
    let id = connection.stable_id();
    shared.register(tunnel.clone());
    // The lock may have changed since the hello was checked.
    shared.recheck(&tunnel);
    // One device needs few tunnels (reconnects briefly overlap): beyond the
    // limit the oldest are closed, so one grant cannot fill the node.
    let mut mine: Vec<Arc<Tunnel>> = shared
        .tunnel_list()
        .into_iter()
        .filter(|other| other.client == client)
        .collect();
    mine.sort_by_key(|other| other.opened);
    let excess = mine
        .len()
        .saturating_sub(shared.options.max_tunnels_per_client);
    for old in mine.iter().take(excess) {
        old.close(close::NORMAL, "replaced by a newer tunnel from this device");
    }
    run_tunnel(&shared, &tunnel, send, recv, streams, &cancel).await;
    shared.unregister(id);
    debug!(%client, "tunnel closed");
}

fn has_direct_path(connection: &Connection) -> bool {
    connection
        .paths()
        .iter()
        .any(|path| path.is_selected() && path.is_ip())
}

fn has_backup_direct_path(connection: &Connection) -> bool {
    connection
        .paths()
        .iter()
        .any(|path| path.is_ip() && !path.is_selected())
}

async fn wait_for_direct(shared: &Arc<Shared>, tunnel: &Arc<Tunnel>, grace: Duration) -> bool {
    let deadline = Instant::now() + grace;
    let mut evicted_at: Option<Instant> = None;
    loop {
        if has_direct_path(&tunnel.connection) {
            return true;
        }
        // `iroh` 1.6 selects one active path per remote EndpointId across all open
        // connections and only clears `selected_path` when all connections close.
        // When a client switches networks without its old socket delivering
        // CONNECTION_CLOSE, the zombie connection keeps the dead IP path selected
        // and leaves this newer connection's validated IP path in Backup. Evicting
        // older connections and returning fast lets the client reopen a clean
        // connection in < 1s instead of waiting out the full 10s grace window.
        if let Some(since) = evicted_at {
            if since.elapsed() >= Duration::from_millis(200) {
                return false;
            }
        } else if has_backup_direct_path(&tunnel.connection) {
            evicted_at = Some(Instant::now());
            let current_id = tunnel.connection.stable_id();
            for old in shared.tunnel_list() {
                if old.client == tunnel.client
                    && old.connection.stable_id() != current_id
                    && old.opened <= tunnel.opened
                {
                    old.close(close::NORMAL, "replaced after client network change");
                }
            }
        }
        if Instant::now() >= deadline {
            return false;
        }
        sleep(Duration::from_millis(50)).await;
    }
}

async fn run_tunnel(
    shared: &Arc<Shared>,
    tunnel: &Arc<Tunnel>,
    mut send: SendStream,
    mut recv: RecvStream,
    limit: Arc<Semaphore>,
    cancel: &CancellationToken,
) {
    let streams = async {
        while let Ok((mut stream_send, stream_recv)) = tunnel.connection.accept_bi().await {
            let Ok(permit) = limit.clone().try_acquire_owned() else {
                refuse_stream(
                    &mut stream_send,
                    RefusalCode::TargetUnreachable,
                    "the node is busy, try again shortly".into(),
                )
                .await;
                continue;
            };
            tokio::spawn(handle_stream(
                shared.clone(),
                tunnel.clone(),
                stream_send,
                stream_recv,
                permit,
            ));
        }
    };
    // A device certificate that ends also ends the tunnel (local clock).
    // Which certificate counts may change with the lock.
    let certificate_expiry = async {
        let mut lock_changed = shared.lock_changed.subscribe();
        loop {
            let ends = tunnel.certified().and_then(|cert| cert.expires_at);
            let wait = async {
                match ends {
                    Some(at) => {
                        sleep(Duration::from_secs(at.saturating_sub(unix_now()).max(1))).await;
                    }
                    None => std::future::pending::<()>().await,
                }
            };
            tokio::select! {
                () = wait => {
                    tunnel.close(close::INVALID_GRANT, "the device certificate expired");
                    break;
                }
                changed = lock_changed.changed() => {
                    if changed.is_err() {
                        std::future::pending::<()>().await;
                    }
                }
            }
        }
    };
    let control = async {
        loop {
            match wire::read_frame::<_, ClientFrame>(&mut recv).await {
                Ok(ClientFrame::Renew { grant }) => {
                    let reply = match shared.admit(&grant, &tunnel.client) {
                        Ok(claims) => {
                            let expires_at = claims.exp;
                            *tunnel.claims.lock().unwrap_or_else(PoisonError::into_inner) = claims;
                            NodeFrame::Renewed { expires_at }
                        }
                        Err((code, message)) => NodeFrame::Refused { code, message },
                    };
                    if wire::write_frame(&mut send, &reply).await.is_err() {
                        break;
                    }
                }
                Ok(_) => {
                    tunnel.close(close::PROTOCOL, "unexpected frame on the control stream");
                    break;
                }
                Err(_) => {
                    tunnel.close(close::NORMAL, "control stream closed");
                    break;
                }
            }
        }
    };
    let expiry = async {
        loop {
            let expires_at = tunnel.claims().exp;
            let deadline = expires_at.saturating_add(CLOCK_SKEW_SECS);
            let wait = deadline.saturating_sub(shared.now()).max(1);
            sleep(Duration::from_secs(wait)).await;
            if tunnel.claims().exp <= expires_at && shared.now() >= deadline {
                tunnel.close(close::GRANT_EXPIRED, "the grant expired");
                break;
            }
        }
    };
    let relay_watch = async {
        let mut lost_since: Option<Instant> = None;
        loop {
            sleep(Duration::from_secs(1)).await;
            let blocked = shared.meter.blocked();
            if (!blocked && tunnel.claims().relay) || has_direct_path(&tunnel.connection) {
                lost_since = None;
                continue;
            }
            let first_loss = lost_since.is_none();
            let since = *lost_since.get_or_insert_with(Instant::now);
            if (blocked && first_loss) || since.elapsed() >= shared.options.relay_cutoff {
                info!(client = %tunnel.client, "no direct path and no relay allowance, cutting streams");
                tunnel.cut_data();
                lost_since = Some(Instant::now());
            }
        }
    };
    tokio::select! {
        () = cancel.cancelled() => tunnel.close(close::SHUTDOWN, "the node is shutting down"),
        _ = tunnel.connection.closed() => {}
        () = streams => {}
        () = control => {}
        () = expiry => {}
        () = relay_watch => {}
        () = certificate_expiry => {}
    }
}

/// Answers one lock request on its own stream. The tunnel was admitted (a
/// valid grant, and a certificate if the node is locked); a change of the
/// lock then re-checks every tunnel, this one included, after the answer
/// went out.
async fn handle_lock_request(
    shared: &Arc<Shared>,
    tunnel: &Arc<Tunnel>,
    mut send: SendStream,
    request: ClientFrame,
) {
    let claims = tunnel.claims();
    let answer = shared.check_grant(&claims).and_then(|()| match request {
        ClientFrame::SetLock { keys } => {
            shared.first_lock(&claims, keys).map(|frame| (frame, true))
        }
        ClientFrame::ChangeLock { change } => {
            shared.change_lock(&change).map(|frame| (frame, true))
        }
        _ => Ok((Shared::lock_frame(&shared.lock_state()), false)),
    });
    match answer {
        Ok((frame, changed)) => {
            if wire::write_frame(&mut send, &frame).await.is_ok() && send.finish().is_ok() {
                let _ = timeout(Duration::from_millis(500), send.stopped()).await;
            }
            if changed {
                shared.lock_changed();
            }
        }
        Err((code, message)) => {
            info!(client = %tunnel.client, ?code, %message, "lock request refused");
            refuse_stream(&mut send, code, message).await;
        }
    }
}

async fn handle_stream(
    shared: Arc<Shared>,
    tunnel: Arc<Tunnel>,
    mut send: SendStream,
    mut recv: RecvStream,
    _permit: OwnedSemaphorePermit,
) {
    let open = timeout(
        shared.options.handshake_timeout,
        wire::read_frame::<_, ClientFrame>(&mut recv),
    )
    .await;
    let service = match open {
        Ok(Ok(ClientFrame::Open { service })) => service,
        Ok(Ok(
            request @ (ClientFrame::LockStatus
            | ClientFrame::SetLock { .. }
            | ClientFrame::ChangeLock { .. }),
        )) => {
            handle_lock_request(&shared, &tunnel, send, request).await;
            return;
        }
        _ => {
            refuse_stream(&mut send, RefusalCode::Protocol, "expected open".into()).await;
            return;
        }
    };
    let claims = tunnel.claims();
    let (target, service_cut) =
        match shared.check_open(&claims, tunnel.certified().as_ref(), &service) {
            Ok(open) => open,
            Err((code, message)) => {
                refuse_stream(&mut send, code, message).await;
                return;
            }
        };
    if (!claims.relay || shared.meter.blocked())
        && !wait_for_direct(&shared, &tunnel, shared.options.direct_grace).await
    {
        // Refresh STUN / relay path state in case an upstream NAT or PPPoE
        // lease rotated without changing the host's local interface.
        shared.request_network_refresh();
        refuse_stream(
            &mut send,
            RefusalCode::DirectPathRequired,
            "no direct connection yet, and this node's owner has no relay allowance".into(),
        )
        .await;
        return;
    }
    if shared.targets_management(&target).await {
        warn!(%service, "a service points at this node's own management page; refusing");
        refuse_stream(
            &mut send,
            RefusalCode::TargetUnreachable,
            "this service points at the node's own management page".into(),
        )
        .await;
        return;
    }
    let tcp = match timeout(shared.options.connect_timeout, TcpStream::connect(&target)).await {
        Ok(Ok(tcp)) => tcp,
        Ok(Err(error)) => {
            warn!(%service, %error, "service unreachable");
            refuse_stream(
                &mut send,
                RefusalCode::TargetUnreachable,
                "the service refused".into(),
            )
            .await;
            return;
        }
        Err(_) => {
            refuse_stream(
                &mut send,
                RefusalCode::TargetUnreachable,
                "the service did not answer".into(),
            )
            .await;
            return;
        }
    };
    let _ = tcp.set_nodelay(true);
    debug!(
        %service,
        paths = ?tunnel
            .connection
            .paths()
            .iter()
            .map(|path| format!("{}{}", path.remote_addr(), if path.is_selected() { "*" } else { "" }))
            .collect::<Vec<_>>(),
        "stream open"
    );
    if wire::write_frame(&mut send, &NodeFrame::Opened)
        .await
        .is_err()
    {
        return;
    }
    let data = tunnel.data_token();
    let mut quic = meter::Metered {
        inner: tokio::io::join(recv, send),
        connection: &tunnel.connection,
        meter: &shared.meter,
    };
    let mut tcp = tcp;
    tokio::select! {
        () = data.cancelled() => {
            let _ = quic.inner.writer_mut().reset(VarInt::from_u32(close::INVALID_GRANT));
            let _ = quic.inner.reader_mut().stop(VarInt::from_u32(close::INVALID_GRANT));
        }
        () = service_cut.cancelled() => {
            debug!(%service, "the service was removed or changed, ending the stream");
            let _ = quic.inner.writer_mut().reset(VarInt::from_u32(close::NORMAL));
            let _ = quic.inner.reader_mut().stop(VarInt::from_u32(close::NORMAL));
        }
        copied = tokio::io::copy_bidirectional_with_sizes(
            &mut quic,
            &mut tcp,
            STREAM_COPY_BUFFER_BYTES,
            STREAM_COPY_BUFFER_BYTES,
        ) => {
            if let Ok((up, down)) = copied {
                debug!(%service, up, down, "stream finished");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multi_interface_targets_satisfy_iroh_builder_ordering() {
        let identity = SecretIdentity::generate().unwrap();
        let primary = [
            "192.168.1.10".parse().unwrap(),
            "2408:8000::10".parse().unwrap(),
        ];
        let targets = crate::netinfo::build_bind_targets(
            &[
                ("192.168.1.10".parse().unwrap(), 24),
                ("192.168.2.10".parse().unwrap(), 24),
                ("2408:8000::10".parse().unwrap(), 64),
                ("fd00::2".parse().unwrap(), 64),
            ],
            &primary,
            false,
        );
        assert_eq!(targets.len(), 4);
        apply_bind_targets(base_endpoint_builder(&identity, &[], &[]), &targets, 0)
            .expect("iroh EndpointBuilder must accept ordered multi-NIC bind targets");
    }

    #[tokio::test]
    async fn explicit_loopback_bind_restricts_bound_sockets() {
        let identity = SecretIdentity::generate().unwrap();
        let loopback: std::net::IpAddr = "127.0.0.1".parse().unwrap();
        let endpoint = bind(&identity, &[], 0, &[loopback], &[]).await.unwrap();
        let sockets = endpoint.bound_sockets();
        assert_eq!(sockets.len(), 1);
        assert_eq!(sockets[0].ip(), loopback);
        endpoint.close().await;
    }
}
