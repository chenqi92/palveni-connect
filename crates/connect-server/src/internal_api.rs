//! The internal API (`/internal/v1/*`) for the operator's own systems on the
//! private network, such as its website: look up and change the accounts of
//! the site's users (found by identity provider and subject), provision them
//! ahead of their first sign-in, remove them when the person is gone at the
//! site, list the accounts of the configured identity providers and change
//! or delete them by account id, read the live relay figures, and flip the
//! data-relay switch.
//!
//! It exists only with an `[internal]` section in the configuration, on a
//! listener of its own, never on the public API. Before any handler runs:
//!
//! 1. the TCP peer address must lie in `[internal] allow` (forwarding
//!    headers are never looked at); any other connection is closed before a
//!    byte of it is read;
//! 2. the caller presents a service token (`pci_`), created on the server
//!    with `palveni-connect internal-token create` and stored only as a hash;
//! 3. limits apply: body size, request time, requests per token, requests
//!    in flight. It answers servers only: there are no CORS headers, and any
//!    request a browser marks (`Origin`, `Sec-Fetch-Mode`) is refused.
//!
//! Every change is audited with the token's label and, when the caller sends
//! `X-Palveni-Actor`, the id of the person at its site who acted. Requests
//! and answers are JSON with camelCase fields; errors use the API's
//! `{"error": "...", "message": "..."}` body.

mod family;

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::connect_info::Connected;
use axum::extract::rejection::{PathRejection, QueryRejection};
use axum::extract::{ConnectInfo, DefaultBodyLimit, FromRequestParts, Path, Query, Request, State};
use axum::http::request::Parts;
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::serve::IncomingStream;
use axum::{Json, Router};
use palveni_connect_proto::api::{ErrorBody, RelayDirectory};
use palveni_connect_proto::time::unix_now;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Notify;
use tracing::debug;

use crate::api::{ApiError, ApiJson, bearer};
use crate::auth::AttemptLimiter;
use crate::config::{IdentityProvider, InternalConfig};
use crate::error::Error;
use crate::ops::identities;
use crate::ops::internal::{
    self, AccountPage, AccountPatch, AccountQuery, AccountRemoval, AccountSummary, IdentityAccount,
    IdentityPatch, IdentityRemoval, InternalStats, RelaySwitch, RelaySwitchPatch, Removed,
};
use crate::store::internal_tokens::{self, InternalToken};
use crate::store::{AuditActor, Store};

/// Request bodies are small JSON objects.
pub const BODY_LIMIT: usize = 16 * 1024;
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
pub const MAX_IN_FLIGHT: usize = 64;
/// Requests one token may make per minute.
pub const REQUESTS_PER_MINUTE: u32 = 600;
/// Requests without a valid token one address may make per ten minutes.
const FAILURES_PER_WINDOW: u32 = 30;
/// Names the person at the operator's site who made a change, for the audit
/// log (sanitized, at most 64 characters).
pub const ACTOR_HEADER: &str = "x-palveni-actor";

pub struct InternalState {
    pub store: Store,
    /// The relays this process runs itself.
    pub relays: RelayDirectory,
    /// Wakes the relay revalidation task after access changed.
    pub access_changed: Arc<Notify>,
    pub identity_providers: Arc<Vec<IdentityProvider>>,
    /// Their ids: the accounts the internal API reaches by id are those
    /// linked to an identity at one of them.
    provider_ids: Arc<Vec<String>>,
    pub config: InternalConfig,
    per_token: AttemptLimiter,
    family_codes: AttemptLimiter,
    failures: AttemptLimiter,
}

impl InternalState {
    pub fn new(
        store: Store,
        relays: RelayDirectory,
        access_changed: Arc<Notify>,
        identity_providers: Vec<IdentityProvider>,
        config: InternalConfig,
    ) -> Self {
        Self {
            store,
            relays,
            access_changed,
            provider_ids: Arc::new(
                identity_providers
                    .iter()
                    .map(|provider| provider.id.clone())
                    .collect(),
            ),
            identity_providers: Arc::new(identity_providers),
            config,
            family_codes: AttemptLimiter::new(20, Duration::from_secs(600)),
            per_token: AttemptLimiter::new(REQUESTS_PER_MINUTE, Duration::from_secs(60)),
            failures: AttemptLimiter::new(FAILURES_PER_WINDOW, Duration::from_secs(600)),
        }
    }
}

// --------------------------------------------------------------- listener

/// The TCP peer of an internal API connection.
#[derive(Debug, Clone, Copy)]
pub struct InternalPeer(pub SocketAddr);

/// Accepts only connections whose peer address the allow-list names; the
/// others are closed at once, before anything of them is read.
pub struct AllowListListener {
    inner: TcpListener,
    config: InternalConfig,
}

impl AllowListListener {
    pub fn new(inner: TcpListener, config: InternalConfig) -> Self {
        Self { inner, config }
    }
}

impl axum::serve::Listener for AllowListListener {
    type Io = TcpStream;
    type Addr = SocketAddr;

    async fn accept(&mut self) -> (TcpStream, SocketAddr) {
        loop {
            let (stream, peer) = axum::serve::Listener::accept(&mut self.inner).await;
            if self.config.allows(peer.ip()) {
                return (stream, peer);
            }
            // Peer addresses stay out of logs at the default level.
            debug!(%peer, "internal API: connection from outside the allow-list closed");
            // Reset rather than close politely: nothing is said to them.
            let _ = stream.set_zero_linger();
            drop(stream);
        }
    }

    fn local_addr(&self) -> std::io::Result<SocketAddr> {
        self.inner.local_addr()
    }
}

impl Connected<IncomingStream<'_, AllowListListener>> for InternalPeer {
    fn connect_info(stream: IncomingStream<'_, AllowListListener>) -> Self {
        Self(*stream.remote_addr())
    }
}

// ----------------------------------------------------------------- gates

type Shared = State<Arc<InternalState>>;
type AppResult<T> = Result<T, ApiError>;

fn error_response(status: StatusCode, code: &str, message: &str) -> Response {
    (
        status,
        Json(ErrorBody {
            error: code.to_owned(),
            message: message.to_owned(),
        }),
    )
        .into_response()
}

pub fn router(state: Arc<InternalState>) -> Router {
    Router::new()
        .route(
            "/internal/v1/identities/{provider}/{subject}",
            get(lookup)
                .put(provision)
                .patch(patch_identity)
                .delete(remove_identity),
        )
        .merge(family::routes())
        .route("/internal/v1/accounts", get(list_accounts))
        .route(
            "/internal/v1/accounts/{id}",
            get(get_account).patch(patch_account).delete(remove_account),
        )
        .route("/internal/v1/stats", get(stats))
        .route(
            "/internal/v1/settings",
            get(get_settings).patch(patch_settings),
        )
        .fallback(|| async { ApiError(Error::NotFound) })
        .method_not_allowed_fallback(|| async {
            error_response(
                StatusCode::METHOD_NOT_ALLOWED,
                "method_not_allowed",
                "this method is not allowed here",
            )
        })
        .layer(DefaultBodyLimit::max(BODY_LIMIT))
        .layer(axum::middleware::from_fn(servers_only))
        .layer(axum::middleware::from_fn(guard))
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            allowed_peer,
        ))
        .with_state(state)
}

/// The listener already closed connections from elsewhere; this checks the
/// peer of every request again, before anything else.
async fn allowed_peer(
    State(state): Shared,
    request: Request,
    next: axum::middleware::Next,
) -> Response {
    let allowed = request
        .extensions()
        .get::<ConnectInfo<InternalPeer>>()
        .is_some_and(|ConnectInfo(InternalPeer(peer))| state.config.allows(peer.ip()));
    if !allowed {
        return ApiError(Error::forbidden("not allowed from this address")).into_response();
    }
    next.run(request).await
}

/// Bounds requests in flight and their duration, and keeps answers out of
/// caches.
async fn guard(request: Request, next: axum::middleware::Next) -> Response {
    static IN_FLIGHT: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(MAX_IN_FLIGHT);
    let mut response = match IN_FLIGHT.try_acquire() {
        Err(_) => ApiError(Error::RateLimited).into_response(),
        Ok(_permit) => match tokio::time::timeout(REQUEST_TIMEOUT, next.run(request)).await {
            Ok(response) => response,
            Err(_) => error_response(
                StatusCode::REQUEST_TIMEOUT,
                "timeout",
                "the request took too long",
            ),
        },
    };
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

/// Browsers never get an answer: no CORS, and requests they mark are refused.
async fn servers_only(request: Request, next: axum::middleware::Next) -> Response {
    let headers = request.headers();
    if headers.contains_key(header::ORIGIN) || headers.contains_key("sec-fetch-mode") {
        return ApiError(Error::forbidden(
            "the internal API answers servers only, not browsers",
        ))
        .into_response();
    }
    next.run(request).await
}

/// A caller with a valid service token.
pub struct ServiceCaller {
    pub token: InternalToken,
    /// From `X-Palveni-Actor`, sanitized.
    pub site_actor: Option<String>,
}

impl ServiceCaller {
    /// How the audit log names this caller.
    pub fn audit_label(&self) -> String {
        internal::actor_label(&self.token, self.site_actor.as_deref())
    }
}

impl FromRequestParts<Arc<InternalState>> for ServiceCaller {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &Arc<InternalState>,
    ) -> Result<Self, Self::Rejection> {
        let peer = parts
            .extensions
            .get::<ConnectInfo<InternalPeer>>()
            .map(|ConnectInfo(InternalPeer(peer))| peer.ip().to_string())
            .unwrap_or_default();
        // Only failures count, so a busy site never trips over its own
        // parallel requests; an address that failed too often waits.
        if state.failures.blocked(&peer) {
            return Err(Error::RateLimited.into());
        }
        let secret =
            bearer(&parts.headers, &format!("{}_", internal_tokens::PREFIX)).map(str::to_owned);
        let token = match secret {
            Some(secret) => {
                state
                    .store
                    .call(move |c| internal_tokens::authenticate(c, &secret, unix_now()))
                    .await?
            }
            None => None,
        };
        let Some(token) = token else {
            let _ = state.failures.attempt(&peer);
            return Err(Error::Unauthorized.into());
        };
        state.per_token.attempt(&token.id)?;
        let site_actor = parts.headers.get(ACTOR_HEADER).and_then(|value| {
            internal::sanitize_site_actor(&String::from_utf8_lossy(value.as_bytes()))
        });
        Ok(Self { token, site_actor })
    }
}

/// `{provider}/{subject}` from the path; the provider must be configured.
fn identity_path(
    state: &InternalState,
    path: Result<Path<(String, String)>, PathRejection>,
) -> Result<(IdentityProvider, String), ApiError> {
    let Path((provider, subject)) =
        path.map_err(|rejection| Error::invalid(rejection.body_text()))?;
    let provider = state
        .identity_providers
        .iter()
        .find(|known| known.id == provider)
        .cloned()
        .ok_or_else(|| {
            Error::invalid(format!(
                "no identity provider `{}` is configured on this server",
                provider.chars().take(40).collect::<String>()
            ))
        })?;
    identities::validate_subject(&subject)?;
    Ok((provider, subject))
}

/// `{id}` from the path: an account id.
fn account_path(path: Result<Path<String>, PathRejection>) -> Result<String, ApiError> {
    let Path(id) = path.map_err(|rejection| Error::invalid(rejection.body_text()))?;
    Ok(id)
}

// --------------------------------------------------------------- handlers

async fn lookup(
    State(state): Shared,
    _caller: ServiceCaller,
    path: Result<Path<(String, String)>, PathRejection>,
) -> AppResult<Json<IdentityAccount>> {
    let (provider, subject) = identity_path(&state, path)?;
    let account = state
        .store
        .call(move |c| internal::identity_account(c, &provider.id, &subject, unix_now()))
        .await?;
    Ok(Json(account))
}

/// Creates the account as the person's first sign-in would; `201 Created`
/// when it was created now, `200 OK` when the identity already had one.
async fn provision(
    State(state): Shared,
    caller: ServiceCaller,
    path: Result<Path<(String, String)>, PathRejection>,
) -> AppResult<(StatusCode, Json<IdentityAccount>)> {
    let (provider, subject) = identity_path(&state, path)?;
    let actor = caller.audit_label();
    let (account, created) = state
        .store
        .call(move |c| {
            let now = unix_now();
            let (_, created) =
                identities::provision(c, AuditActor::Service(&actor), &provider, &subject, now)?;
            Ok((
                internal::identity_account(c, &provider.id, &subject, now)?,
                created,
            ))
        })
        .await?;
    let status = if created {
        StatusCode::CREATED
    } else {
        StatusCode::OK
    };
    Ok((status, Json(account)))
}

async fn patch_identity(
    State(state): Shared,
    caller: ServiceCaller,
    path: Result<Path<(String, String)>, PathRejection>,
    ApiJson(patch): ApiJson<IdentityPatch>,
) -> AppResult<Json<IdentityAccount>> {
    let (provider, subject) = identity_path(&state, path)?;
    let actor = caller.audit_label();
    let account = state
        .store
        .call(move |c| {
            internal::patch_identity(
                c,
                AuditActor::Service(&actor),
                &provider.id,
                &subject,
                &patch,
                unix_now(),
            )
        })
        .await?;
    // Running relays re-check their connections now, as after a change in
    // the consoles; nodes and new grants follow at their next sync.
    state.access_changed.notify_one();
    Ok(Json(account))
}

/// Deletes the account when the identity is its only way in, and otherwise
/// only unlinks the identity (see [`internal::remove_identity`]); `200 OK`
/// says which. An identity without an account is `404`.
async fn remove_identity(
    State(state): Shared,
    caller: ServiceCaller,
    path: Result<Path<(String, String)>, PathRejection>,
) -> AppResult<Json<IdentityRemoval>> {
    let (provider, subject) = identity_path(&state, path)?;
    let actor = caller.audit_label();
    let removal = state
        .store
        .call(move |c| {
            internal::remove_identity(
                c,
                AuditActor::Service(&actor),
                &provider.id,
                &subject,
                unix_now(),
            )
        })
        .await?;
    if removal.removed == Removed::Account {
        // Relays drop the account's devices and nodes now, as after a
        // deletion in the app.
        state.access_changed.notify_one();
    }
    Ok(Json(removal))
}

/// One page of the accounts of the configured identity providers, newest
/// first (see [`internal::list_accounts`]).
async fn list_accounts(
    State(state): Shared,
    _caller: ServiceCaller,
    query: Result<Query<AccountQuery>, QueryRejection>,
) -> AppResult<Json<AccountPage>> {
    let Query(query) = query.map_err(|rejection| Error::invalid(rejection.body_text()))?;
    let providers = state.provider_ids.clone();
    let page = state
        .store
        .call(move |c| internal::list_accounts(c, &providers, &query))
        .await?;
    Ok(Json(page))
}

async fn get_account(
    State(state): Shared,
    _caller: ServiceCaller,
    path: Result<Path<String>, PathRejection>,
) -> AppResult<Json<AccountSummary>> {
    let id = account_path(path)?;
    let providers = state.provider_ids.clone();
    let account = state
        .store
        .call(move |c| internal::account(c, &providers, &id))
        .await?;
    Ok(Json(account))
}

async fn patch_account(
    State(state): Shared,
    caller: ServiceCaller,
    path: Result<Path<String>, PathRejection>,
    ApiJson(patch): ApiJson<AccountPatch>,
) -> AppResult<Json<AccountSummary>> {
    let id = account_path(path)?;
    let actor = caller.audit_label();
    let providers = state.provider_ids.clone();
    let account = state
        .store
        .call(move |c| {
            internal::patch_account(
                c,
                AuditActor::Service(&actor),
                &providers,
                &id,
                &patch,
                unix_now(),
            )
        })
        .await?;
    // As after a change through the identity: relays re-check now.
    state.access_changed.notify_one();
    Ok(Json(account))
}

/// Deletes the account with everything in it, as `DELETE /v1/me` does.
async fn remove_account(
    State(state): Shared,
    caller: ServiceCaller,
    path: Result<Path<String>, PathRejection>,
) -> AppResult<Json<AccountRemoval>> {
    let id = account_path(path)?;
    let actor = caller.audit_label();
    let providers = state.provider_ids.clone();
    let removal = state
        .store
        .call(move |c| {
            internal::remove_account(c, AuditActor::Service(&actor), &providers, &id, unix_now())
        })
        .await?;
    // Relays drop the account's devices and nodes now.
    state.access_changed.notify_one();
    Ok(Json(removal))
}

async fn stats(State(state): Shared, _caller: ServiceCaller) -> AppResult<Json<InternalStats>> {
    let own = state.relays.clone();
    Ok(Json(
        state
            .store
            .call(move |c| internal::stats(c, &own, unix_now()))
            .await?,
    ))
}

async fn get_settings(
    State(state): Shared,
    _caller: ServiceCaller,
) -> AppResult<Json<RelaySwitch>> {
    Ok(Json(state.store.call(|c| internal::relay_switch(c)).await?))
}

async fn patch_settings(
    State(state): Shared,
    caller: ServiceCaller,
    ApiJson(patch): ApiJson<RelaySwitchPatch>,
) -> AppResult<Json<RelaySwitch>> {
    let actor = caller.audit_label();
    let switch = state
        .store
        .call(move |c| {
            internal::set_relay_switch(c, AuditActor::Service(&actor), &patch, unix_now())
        })
        .await?;
    state.access_changed.notify_one();
    Ok(Json(switch))
}
