//! Edge relays: relays in other regions that ask the control server whom to
//! admit.
//!
//! An edge needs a configuration file and, the first time it starts, a
//! one-time join token from `palveni-connect edge invite`. After joining it
//! reports to the control server every few seconds. The control server lists
//! its relays in the relay directory while the reports keep arriving, and
//! every endpoint measures its latency to all listed relays and homes on the
//! nearest one, so a node and a phone in different places each pick their
//! own closest relay without DNS-based routing.

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError, RwLock};
use std::time::{Duration, Instant};

use anyhow::Context as _;
use palveni_connect_proto::api::{
    EdgeAdmit, EdgeAdmitReply, EdgeCredentials, EdgeHeartbeat, EdgeHeartbeatReply, EdgeJoin,
    EdgeRelay, EdgeStats, ErrorBody, RelayDirectory, RelayTier, TierEndpoints,
};
use palveni_connect_proto::{EndpointKey, write_private_file};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use tokio::sync::Semaphore;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use tracing::{error, info, warn};

use crate::config::EdgeConfig;
use crate::relay::{Decider, Relays};

pub const HEARTBEAT_EVERY: Duration = Duration::from_secs(10);
const VERSION: &str = env!("CARGO_PKG_VERSION");
/// How long an admission answer is reused.
const ALLOW_FRESH: Duration = Duration::from_secs(60);
const DENY_FRESH: Duration = Duration::from_secs(10);
/// While the control server is unreachable, endpoints admitted within this
/// window stay admitted; unknown endpoints are refused.
const ALLOW_STALE: Duration = Duration::from_secs(600);
const MAX_CACHED: usize = 100_000;
/// Bounds the admission questions in flight, so a flood of handshakes from
/// throwaway keys cannot turn into a flood against the control server.
const MAX_ADMISSIONS_IN_FLIGHT: usize = 32;
const ADMIT_TIMEOUT: Duration = Duration::from_secs(5);
/// Endpoints per heartbeat request; larger edges send several.
const HEARTBEAT_PAGE: usize = 5_000;

#[derive(Debug, thiserror::Error)]
pub enum LinkError {
    #[error("the control server refused this edge's credentials")]
    Unauthorized,
    #[error("the control server answered {status}: {message}")]
    Status { status: u16, message: String },
    #[error("cannot reach the control server: {0}")]
    Transport(#[from] reqwest::Error),
    #[error("this edge has not joined yet")]
    NotJoined,
}

/// The edge's connection to the control server.
#[derive(Debug)]
pub struct ControlLink {
    http: reqwest::Client,
    base: String,
    token: RwLock<Option<String>>,
    enabled: AtomicBool,
    cache: Mutex<HashMap<(RelayTier, EndpointKey), (bool, Instant)>>,
    in_flight: Semaphore,
    /// When the control server last answered a heartbeat.
    last_heard: Mutex<Instant>,
    /// When this edge process started.
    started: Instant,
    /// How long the last heartbeat took, sent along with the next one.
    last_rtt: Mutex<Option<Duration>>,
}

impl ControlLink {
    pub fn new(control_url: &str) -> anyhow::Result<Self> {
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(15))
            .user_agent(concat!("palveni-connect-edge/", env!("CARGO_PKG_VERSION")))
            .build()?;
        Ok(Self {
            http,
            base: control_url.trim_end_matches('/').to_owned(),
            token: RwLock::new(None),
            enabled: AtomicBool::new(false),
            cache: Mutex::new(HashMap::new()),
            in_flight: Semaphore::new(MAX_ADMISSIONS_IN_FLIGHT),
            last_heard: Mutex::new(Instant::now()),
            started: Instant::now(),
            last_rtt: Mutex::new(None),
        })
    }

    async fn post<B: Serialize, R: DeserializeOwned>(
        &self,
        path: &str,
        body: &B,
        token: Option<&str>,
        timeout: Option<Duration>,
    ) -> Result<R, LinkError> {
        let mut request = self.http.post(format!("{}{path}", self.base)).json(body);
        if let Some(token) = token {
            request = request.bearer_auth(token);
        }
        if let Some(timeout) = timeout {
            request = request.timeout(timeout);
        }
        let response = request.send().await?;
        let status = response.status();
        if status == reqwest::StatusCode::UNAUTHORIZED {
            return Err(LinkError::Unauthorized);
        }
        if !status.is_success() {
            let message = response
                .json::<ErrorBody>()
                .await
                .map(|body| body.message)
                .unwrap_or_default();
            return Err(LinkError::Status {
                status: status.as_u16(),
                message,
            });
        }
        Ok(response.json().await?)
    }

    fn token(&self) -> Option<String> {
        self.token
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub async fn join(
        &self,
        join_token: &str,
        relays: Vec<EdgeRelay>,
    ) -> Result<EdgeCredentials, LinkError> {
        let body = EdgeJoin {
            join_token: join_token.to_owned(),
            relays,
            version: VERSION.to_owned(),
        };
        self.post("/v1/edges/join", &body, None, None).await
    }

    fn activate(&self, token: String) {
        *self.token.write().unwrap_or_else(PoisonError::into_inner) = Some(token);
        self.heard();
        self.set_enabled(true);
    }

    fn heard(&self) {
        *self
            .last_heard
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Instant::now();
    }

    fn silent_for(&self) -> Duration {
        self.last_heard
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .elapsed()
    }

    fn set_enabled(&self, enabled: bool) {
        let was = self.enabled.swap(enabled, Ordering::SeqCst);
        if was && !enabled {
            self.cache
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clear();
        }
    }

    fn cached(&self, tier: RelayTier, endpoint: EndpointKey) -> Option<(bool, Instant)> {
        self.cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&(tier, endpoint))
            .copied()
    }

    fn remember(&self, tier: RelayTier, endpoint: EndpointKey, allow: bool) {
        let mut cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
        if cache.len() >= MAX_CACHED {
            cache.retain(|_, (allow, at)| *allow && at.elapsed() < ALLOW_STALE);
            if cache.len() >= MAX_CACHED {
                cache.clear();
            }
        }
        cache.insert((tier, endpoint), (allow, Instant::now()));
    }

    /// Admission for one endpoint that has just proven its key to a relay.
    pub async fn admit(&self, tier: RelayTier, endpoint: EndpointKey) -> bool {
        if !self.enabled.load(Ordering::SeqCst) {
            return false;
        }
        if let Some((allow, at)) = self.cached(tier, endpoint) {
            let fresh = if allow { ALLOW_FRESH } else { DENY_FRESH };
            if at.elapsed() < fresh {
                return allow;
            }
        }
        let Some(token) = self.token() else {
            return false;
        };
        let Ok(_permit) = tokio::time::timeout(ADMIT_TIMEOUT, self.in_flight.acquire()).await
        else {
            warn!(
                tier = tier.as_str(),
                "too many admission checks in flight, refusing"
            );
            return false;
        };
        let request = EdgeAdmit { tier, endpoint };
        match self
            .post::<_, EdgeAdmitReply>(
                "/v1/edge/admit",
                &request,
                Some(&token),
                Some(ADMIT_TIMEOUT),
            )
            .await
        {
            Ok(reply) => {
                self.remember(tier, endpoint, reply.allow);
                reply.allow
            }
            Err(LinkError::Unauthorized) => {
                error!("the control server no longer accepts this edge");
                self.set_enabled(false);
                false
            }
            Err(error) => {
                warn!(tier = tier.as_str(), %error, "admission check failed, using the last answer");
                self.cached(tier, endpoint)
                    .is_some_and(|(allow, at)| allow && at.elapsed() < ALLOW_STALE)
            }
        }
    }

    /// Records that endpoints lost access, so a reconnect is refused at once.
    fn forget(&self, tier: RelayTier, endpoints: &[EndpointKey]) {
        for endpoint in endpoints {
            self.remember(tier, *endpoint, false);
        }
    }

    /// The figures this edge reports about itself: uptime, connected
    /// clients and the round trip of its previous heartbeat.
    fn stats(&self, relays: &Relays) -> EdgeStats {
        let rtt = *self.last_rtt.lock().unwrap_or_else(PoisonError::into_inner);
        EdgeStats {
            uptime_secs: self.started.elapsed().as_secs(),
            clients: relays.client_counts(),
            control_rtt_ms: rtt.map(|rtt| u64::try_from(rtt.as_millis()).unwrap_or(u64::MAX)),
        }
    }

    pub async fn heartbeat(
        &self,
        connected: Vec<TierEndpoints>,
        stats: Option<EdgeStats>,
    ) -> Result<EdgeHeartbeatReply, LinkError> {
        let token = self.token().ok_or(LinkError::NotJoined)?;
        let body = EdgeHeartbeat {
            connected,
            version: VERSION.to_owned(),
            stats,
        };
        let sent = Instant::now();
        let reply = self
            .post("/v1/edge/heartbeat", &body, Some(&token), None)
            .await?;
        *self.last_rtt.lock().unwrap_or_else(PoisonError::into_inner) = Some(sent.elapsed());
        Ok(reply)
    }
}

/// What an edge keeps on disk after joining.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SavedEdge {
    control_url: String,
    relays: Vec<EdgeRelay>,
    credentials: EdgeCredentials,
}

fn load_saved(path: &Path) -> anyhow::Result<Option<SavedEdge>> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(serde_json::from_slice(&bytes).with_context(|| {
            format!("{} is not an edge credentials file", path.display())
        })?)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).with_context(|| format!("cannot read {}", path.display())),
    }
}

fn own_relays(directory: &RelayDirectory) -> Vec<EdgeRelay> {
    let mut relays = Vec::new();
    for tier in [RelayTier::Signal, RelayTier::Data] {
        for relay in directory.tier(tier) {
            relays.push(EdgeRelay {
                tier,
                url: relay.url.clone(),
            });
        }
    }
    relays
}

/// A running edge relay.
pub struct EdgeServer {
    relays: Arc<Relays>,
    link: Arc<ControlLink>,
    credentials: EdgeCredentials,
    cancel: CancellationToken,
    task: JoinHandle<()>,
}

impl EdgeServer {
    /// Starts the relays, joins the control server if this edge has not
    /// joined yet, and starts reporting.
    pub async fn start(config: EdgeConfig, join_token: Option<String>) -> anyhow::Result<Self> {
        Self::start_with(config, join_token, HEARTBEAT_EVERY).await
    }

    pub async fn start_with(
        config: EdgeConfig,
        join_token: Option<String>,
        heartbeat_every: Duration,
    ) -> anyhow::Result<Self> {
        config.validate()?;
        let link = Arc::new(ControlLink::new(&config.control_url)?);
        let relays = Arc::new(Relays::start(&config.relay, Decider::Remote(link.clone())).await?);
        let mine = own_relays(&relays.directory());
        let path = config.credentials_path();
        let saved = match load_saved(&path)? {
            Some(saved)
                if saved.control_url.trim_end_matches('/')
                    != config.control_url.trim_end_matches('/') =>
            {
                anyhow::bail!(
                    "this edge joined {} but the configuration names {}; its token is only for \
                     the server it joined. Delete {} to join the new one.",
                    saved.control_url,
                    config.control_url,
                    path.display()
                );
            }
            Some(saved) => {
                if saved.relays != mine {
                    warn!(
                        "relay URLs changed since this edge joined; the control server still \
                         lists the old ones. Remove the edge and join it again to change them."
                    );
                }
                saved
            }
            None => {
                let token = join_token.context(
                    "this edge has not joined yet: pass the token from `palveni-connect edge \
                     invite` with --join or PALVENI_EDGE_JOIN_TOKEN",
                )?;
                let credentials = link
                    .join(&token, mine.clone())
                    .await
                    .context("joining the control server failed")?;
                let saved = SavedEdge {
                    control_url: config.control_url.clone(),
                    relays: mine,
                    credentials,
                };
                write_private_file(&path, &serde_json::to_vec_pretty(&saved)?)
                    .with_context(|| format!("cannot write {}", path.display()))?;
                info!(edge = %saved.credentials.name, "joined the control server");
                saved
            }
        };
        link.activate(saved.credentials.token.clone());

        let cancel = CancellationToken::new();
        let (task_relays, task_link, stop) = (relays.clone(), link.clone(), cancel.clone());
        let task = tokio::spawn(async move {
            loop {
                report(&task_relays, &task_link).await;
                tokio::select! {
                    () = stop.cancelled() => break,
                    () = tokio::time::sleep(heartbeat_every) => {}
                }
            }
        });
        info!(edge = %saved.credentials.name, "edge relay running");
        Ok(Self {
            relays,
            link,
            credentials: saved.credentials,
            cancel,
            task,
        })
    }

    pub fn name(&self) -> &str {
        &self.credentials.name
    }

    pub fn directory(&self) -> RelayDirectory {
        self.relays.directory()
    }

    /// The per-connection limit of each relay this edge runs (`None`:
    /// unlimited).
    pub fn rate_limits(&self) -> Vec<(RelayTier, Option<crate::config::RateLimit>)> {
        self.relays.rate_limits()
    }

    /// Sends a heartbeat now instead of waiting for the next one.
    pub async fn report_now(&self) {
        report(&self.relays, &self.link).await;
    }

    pub async fn shutdown(self) {
        self.cancel.cancel();
        let _ = self.task.await;
        match Arc::try_unwrap(self.relays) {
            Ok(relays) => relays.shutdown().await,
            Err(_) => warn!("relays still referenced at shutdown"),
        }
    }
}

/// Splits the connected endpoints into heartbeat-sized pages (at least one,
/// so an idle edge still reports).
fn pages(connected: Vec<TierEndpoints>) -> Vec<Vec<TierEndpoints>> {
    let mut pages = vec![Vec::new()];
    let mut size = 0;
    for group in connected {
        for chunk in group.endpoints.chunks(HEARTBEAT_PAGE) {
            if size + chunk.len() > HEARTBEAT_PAGE {
                pages.push(Vec::new());
                size = 0;
            }
            size += chunk.len();
            if let Some(page) = pages.last_mut() {
                page.push(TierEndpoints {
                    tier: group.tier,
                    endpoints: chunk.to_vec(),
                });
            }
        }
    }
    pages
}

async fn report(relays: &Relays, link: &ControlLink) {
    let mut enabled = true;
    let mut disconnect = Vec::new();
    let stats = link.stats(relays);
    for page in pages(relays.connected()) {
        match link.heartbeat(page, Some(stats.clone())).await {
            Ok(reply) => {
                enabled &= reply.enabled;
                disconnect.extend(reply.disconnect);
            }
            Err(LinkError::Unauthorized) => {
                error!("the control server no longer accepts this edge (removed?)");
                link.set_enabled(false);
                relays.disconnect_all();
                return;
            }
            Err(error) => {
                warn!(%error, "heartbeat failed; admitting from recent answers");
                // Without word from the control server, access it withdrew
                // cannot be enforced here: after a while, fail closed.
                if link.silent_for() >= ALLOW_STALE {
                    error!("no answer from the control server for 10 minutes; refusing everyone");
                    link.set_enabled(false);
                    relays.disconnect_all();
                }
                return;
            }
        }
    }
    link.heard();
    link.set_enabled(enabled);
    if !enabled {
        let closed = relays.disconnect_all();
        if closed > 0 {
            warn!(closed, "this edge was disabled by an administrator");
        }
    }
    for group in disconnect {
        link.forget(group.tier, &group.endpoints);
        let closed = relays.disconnect(group.tier, &group.endpoints);
        info!(
            tier = group.tier.as_str(),
            closed, "relay access withdrawn, disconnected"
        );
    }
    relays.drop_superseded();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn heartbeats_are_paged() {
        let key = |seed: u8| SecretIdentityForTests::key(seed);
        let many: Vec<EndpointKey> = (0..12_000u32)
            .map(|i| key(u8::try_from(i % 200).unwrap_or(0)))
            .collect();
        let connected = vec![
            TierEndpoints {
                tier: RelayTier::Signal,
                endpoints: many.clone(),
            },
            TierEndpoints {
                tier: RelayTier::Data,
                endpoints: many[..10].to_vec(),
            },
        ];
        let pages = pages(connected);
        assert_eq!(pages.len(), 3);
        for page in &pages {
            let size: usize = page.iter().map(|group| group.endpoints.len()).sum();
            assert!(size <= HEARTBEAT_PAGE);
        }
        let total: usize = pages
            .iter()
            .flatten()
            .map(|group| group.endpoints.len())
            .sum();
        assert_eq!(total, 12_010);
        // An idle edge still reports.
        assert_eq!(super::pages(Vec::new()).len(), 1);
    }

    struct SecretIdentityForTests;

    impl SecretIdentityForTests {
        fn key(seed: u8) -> EndpointKey {
            palveni_connect_proto::SecretIdentity::from_secret_bytes(&[seed; 32]).public()
        }
    }
}
