//! Palveni Connect control server.
//!
//! One process serves the account API and runs the signal and data relays.
//! It never carries tunnel payloads itself: a tunnel is either direct between
//! an app and a home node, or forwarded as ciphertext by a relay.

pub mod admin_api;
pub mod api;
pub mod auth;
pub mod cidr;
pub mod config;
pub mod console;
pub mod edge;
pub mod error;
pub mod internal_api;
pub mod ops;
pub mod policy;
pub mod quota;
pub mod relay;
pub mod store;
pub mod web;

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Context as _;
use palveni_connect_proto::api::RelayDirectory;
use palveni_connect_proto::time::unix_now;
use palveni_connect_proto::{EndpointKey, SecretIdentity};
use tokio::sync::Notify;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use tracing::{info, warn};

use crate::api::AppState;
use crate::config::{Config, RateLimit};
use crate::internal_api::{AllowListListener, InternalPeer, InternalState};
use crate::policy::RelayTier;
use crate::relay::{Decider, Relays};
use crate::store::Store;
use crate::store::relay_status::{self, RelayStatus};

/// How often admitted relay connections are re-checked without a trigger.
const REVALIDATE_EVERY: Duration = Duration::from_secs(15);
const PRUNE_EVERY: Duration = Duration::from_secs(600);

/// Identity providers name their channels in the configuration (`channel`
/// and `app_channels`), but channels live in the database: point out names
/// that match none (sign-ups into such a channel are refused until it is
/// created).
fn warn_about_missing_channels(config: &Config, store: &Store) {
    for provider in &config.identity_providers {
        for name in provider.channel_names() {
            let found = store.call_blocking(|c| crate::store::channels::by_name(c, name));
            if !matches!(found, Ok(Some(_))) {
                warn!(
                    provider = %provider.id,
                    channel = %name,
                    "identity provider names a channel that does not exist; \
                     create it with `palveni-connect channel add`"
                );
            }
        }
    }
}

/// With the internal API on, account relay modes are meant to be set
/// through it; point out providers whose tickets would overwrite them.
fn warn_about_ticket_relay_modes(config: &Config) {
    if config.internal.is_none() {
        return;
    }
    for provider in config
        .identity_providers
        .iter()
        .filter(|provider| provider.relay_from_ticket)
    {
        warn!(
            provider = %provider.id,
            "this identity provider's tickets set the data-relay mode at every sign-in, \
             overwriting changes made through the internal API; set relay_from_ticket = false \
             to manage relay access through the internal API only"
        );
    }
}

/// A running server.
pub struct ConnectServer {
    api_addr: SocketAddr,
    internal_addr: Option<SocketAddr>,
    relay_directory: RelayDirectory,
    server_key: EndpointKey,
    store: Store,
    relays: Arc<Relays>,
    access_changed: Arc<Notify>,
    cancel: CancellationToken,
    tasks: Vec<JoinHandle<()>>,
}

impl ConnectServer {
    /// Opens the database, loads or creates the signing key, starts the
    /// relays and the API.
    pub async fn start(config: Config) -> anyhow::Result<Self> {
        config.validate()?;
        std::fs::create_dir_all(&config.data_dir)
            .with_context(|| format!("cannot create {}", config.data_dir.display()))?;
        // The signing key and the database live here.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&config.data_dir, std::fs::Permissions::from_mode(0o700))
                .with_context(|| format!("cannot restrict {}", config.data_dir.display()))?;
        }
        let store = Store::open(&config.database_path())?;
        let key = SecretIdentity::load_or_create(&config.key_path())?;
        Self::start_with(config, store, key).await
    }

    /// Like [`Self::start`] with an already opened store and key (tests).
    pub async fn start_with(
        config: Config,
        store: Store,
        key: SecretIdentity,
    ) -> anyhow::Result<Self> {
        let server_key = key.public();
        let started_at = unix_now();
        warn_about_missing_channels(&config, &store);
        warn_about_ticket_relay_modes(&config);
        let own = Arc::new(std::sync::RwLock::new(RelayDirectory::default()));
        let decider = Decider::Local {
            store: store.clone(),
            own: own.clone(),
        };
        let relays = Arc::new(Relays::start(&config.relay, decider).await?);
        let relay_directory = relays.directory();
        *own.write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = relay_directory.clone();
        let access_changed = Arc::new(Notify::new());
        let state = Arc::new(AppState::new(
            store.clone(),
            Arc::new(key),
            relay_directory.clone(),
            access_changed.clone(),
            api::ApiSettings {
                admin_api: config.api.admin,
                web_console: config.api.web,
                client_ip_header: config
                    .api
                    .client_ip_header
                    .as_deref()
                    .and_then(|name| axum::http::HeaderName::try_from(name).ok()),
                trusted_proxies: config.api.trusted_proxies.clone(),
                identity_providers: config.identity_providers.clone(),
            },
        )?);
        let listener = tokio::net::TcpListener::bind(config.api.bind)
            .await
            .with_context(|| format!("cannot bind the API on {}", config.api.bind))?;
        let api_addr = listener.local_addr()?;
        let internal_listener = match &config.internal {
            Some(internal) => Some(
                tokio::net::TcpListener::bind(internal.bind)
                    .await
                    .with_context(|| {
                        format!("cannot bind the internal API on {}", internal.bind)
                    })?,
            ),
            None => None,
        };
        let cancel = CancellationToken::new();
        let mut tasks = Vec::new();

        let shutdown = cancel.clone();
        let app = api::router(state).into_make_service_with_connect_info::<SocketAddr>();
        tasks.push(tokio::spawn(async move {
            let served = axum::serve(listener, app)
                .with_graceful_shutdown(shutdown.cancelled_owned())
                .await;
            if let Err(error) = served {
                warn!(%error, "API server stopped");
            }
        }));

        // The internal API, on its own listener, only when configured.
        let internal_addr = match (&config.internal, internal_listener) {
            (Some(internal), Some(listener)) => {
                let addr = listener.local_addr()?;
                let state = Arc::new(InternalState::new(
                    store.clone(),
                    relay_directory.clone(),
                    access_changed.clone(),
                    config.identity_providers.clone(),
                    internal.clone(),
                ));
                let app = internal_api::router(state)
                    .into_make_service_with_connect_info::<InternalPeer>();
                let listener = AllowListListener::new(listener, internal.clone());
                let shutdown = cancel.clone();
                tasks.push(tokio::spawn(async move {
                    let served = axum::serve(listener, app)
                        .with_graceful_shutdown(shutdown.cancelled_owned())
                        .await;
                    if let Err(error) = served {
                        warn!(%error, "internal API stopped");
                    }
                }));
                info!(%addr, allowed = internal.allow.len(), "internal API listening");
                Some(addr)
            }
            _ => None,
        };

        let (relays_for_task, notify, stop) =
            (relays.clone(), access_changed.clone(), cancel.clone());
        tasks.push(tokio::spawn(async move {
            loop {
                tokio::select! {
                    () = stop.cancelled() => break,
                    () = notify.notified() => {}
                    () = tokio::time::sleep(REVALIDATE_EVERY) => {}
                }
                relays_for_task.revalidate().await;
                relays_for_task.drop_superseded();
            }
        }));

        // Live figures for the consoles, and the end of a web console opening.
        let (status_store, status_relays, stop) = (store.clone(), relays.clone(), cancel.clone());
        tasks.push(tokio::spawn(async move {
            loop {
                let now = unix_now();
                let mut status = RelayStatus {
                    source: relay_status::LOCAL.to_owned(),
                    version: Some(env!("CARGO_PKG_VERSION").to_owned()),
                    started_at: Some(started_at),
                    reported_at: now,
                    ..RelayStatus::default()
                };
                status.set_clients(&status_relays.client_counts());
                let recorded = status_store
                    .call(move |c| {
                        relay_status::record(c, &status)?;
                        ops::web_console::expire(c, now)?;
                        Ok(())
                    })
                    .await;
                if let Err(error) = recorded {
                    warn!(%error, "cannot record the relay figures");
                }
                tokio::select! {
                    () = stop.cancelled() => break,
                    () = tokio::time::sleep(Duration::from_secs(relay_status::REPORT_EVERY_SECS)) => {}
                }
            }
        }));

        let (prune_store, stop) = (store.clone(), cancel.clone());
        tasks.push(tokio::spawn(async move {
            loop {
                if let Err(error) = prune_store.call(|c| ops::prune(c, unix_now())).await {
                    warn!(%error, "housekeeping failed");
                }
                tokio::select! {
                    () = stop.cancelled() => break,
                    () = tokio::time::sleep(PRUNE_EVERY) => {}
                }
            }
        }));

        info!(%api_addr, key = %server_key, "Palveni Connect is running");
        Ok(Self {
            api_addr,
            internal_addr,
            relay_directory,
            server_key,
            store,
            relays,
            access_changed,
            cancel,
            tasks,
        })
    }

    pub fn api_addr(&self) -> SocketAddr {
        self.api_addr
    }

    pub fn api_url(&self) -> String {
        format!("http://{}", self.api_addr)
    }

    /// Where the internal API listens; `None` without an `[internal]`
    /// section.
    pub fn internal_addr(&self) -> Option<SocketAddr> {
        self.internal_addr
    }

    /// The per-connection limit of each relay this server runs (`None`:
    /// unlimited).
    pub fn relay_rate_limits(&self) -> Vec<(RelayTier, Option<RateLimit>)> {
        self.relays.rate_limits()
    }

    /// The relays this server runs itself, regardless of the current
    /// settings (edges not included).
    pub fn relays(&self) -> &RelayDirectory {
        &self.relay_directory
    }

    pub fn server_key(&self) -> EndpointKey {
        self.server_key
    }

    pub fn store(&self) -> &Store {
        &self.store
    }

    /// Re-checks relay connections now (also done periodically and after
    /// changes made through the API). Returns how many were closed.
    pub async fn revalidate_relays(&self) -> usize {
        self.relays.revalidate().await
    }

    /// Asks the background task to re-check relay connections soon.
    pub fn notify_access_changed(&self) {
        self.access_changed.notify_one();
    }

    pub async fn shutdown(self) {
        self.cancel.cancel();
        for task in self.tasks {
            let _ = task.await;
        }
        match Arc::try_unwrap(self.relays) {
            Ok(relays) => relays.shutdown().await,
            Err(_) => warn!("relays still referenced at shutdown"),
        }
    }
}
