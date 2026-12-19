//! HTTP API (`/v1`).
//!
//! Handlers stay thin: authenticate, run one [`ops`] function in a database
//! transaction, and map the result. Three kinds of bearer token exist and
//! live in separate tables, so one can never be used as another:
//! sessions (`pcs_`, people), node tokens (`pcn_`, home nodes), edge tokens
//! (`pce_`, edge relays), and the one-time enrollment keys (`pck_`) and edge
//! invitations (`pcj_`).

mod family;

use std::sync::Arc;
use std::time::Duration;

use std::net::{IpAddr, SocketAddr};

use axum::extract::rejection::JsonRejection;
use axum::extract::{
    ConnectInfo, DefaultBodyLimit, FromRequest, FromRequestParts, Path, Request, State,
};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, patch, post};
use axum::{Json, Router};
use palveni_connect_proto::SecretIdentity;
use palveni_connect_proto::api::{
    AdminCreateUser, AdminUserPatch, AdminUserView, Challenge, Credentials, DeviceView, EdgeAdmit,
    EdgeAdmitReply, EdgeCredentials, EdgeHeartbeat, EdgeHeartbeatReply, EdgeInvite,
    EdgeInviteReply, EdgeJoin, EdgePatch, EdgeView, EnrollApprove, EnrollKey, EnrollPoll,
    EnrollPollResult, EnrollStart, EnrollStarted, EnrollWithKey, ErrorBody, GrantReply,
    GrantRequest, NodeCredentials, NodeSync, NodeSyncReply, NodeView, RegisterDevice,
    RegistrationMode, RelayDirectory, ServerInfo, Session, Settings, SettingsPatch, ShareRequest,
    ShareView, UserView,
};
use palveni_connect_proto::api::{LinkedIdentity, TicketExchange};
use palveni_connect_proto::proof::ProofPurpose;
use palveni_connect_proto::ticket::{TicketClaims, TicketRules, verify_ticket};
use palveni_connect_proto::time::unix_now;
use tokio::sync::Notify;
use tracing::error;

use crate::auth::{AttemptLimiter, hash_password, verify_password};
use crate::error::Error;
use crate::ops;
use crate::store::devices::Device;
use crate::store::edges::{self, Edge};
use crate::store::users::{self, User};
use crate::store::{Store, challenges, sessions, settings};

/// Heartbeats list every endpoint an edge serves, so they may be large.
const HEARTBEAT_BODY_LIMIT: usize = 4 * 1024 * 1024;

pub struct AppState {
    pub store: Store,
    pub server_key: Arc<SecretIdentity>,
    /// The relays this process runs itself (whatever the current settings).
    pub relays: RelayDirectory,
    /// Login attempts per username.
    pub login_limiter: AttemptLimiter,
    /// Attempts per client address (logins, sign-ups, code approvals).
    pub address_limiter: AttemptLimiter,
    /// Code approvals per account.
    pub code_limiter: AttemptLimiter,
    /// Code approvals across every account.
    pub global_code_limiter: AttemptLimiter,
    /// Device registrations per account.
    pub device_limiter: AttemptLimiter,
    /// Keys the networks pending enrollments remember (see
    /// [`crate::store::enroll::NetworkKey`]); made afresh at every start.
    pub enroll_networks: crate::store::enroll::NetworkKey,
    /// Header naming the client address when behind a reverse proxy.
    pub client_ip_header: Option<axum::http::HeaderName>,
    /// Proxies skipped from the end of that header (see `ApiConfig`).
    pub trusted_proxies: Arc<Vec<crate::cidr::Cidr>>,
    /// Services whose sign-in tickets are accepted.
    pub identity_providers: Arc<Vec<crate::config::IdentityProvider>>,
    /// Wakes the relay revalidation task after access changed.
    pub access_changed: Arc<Notify>,
    /// Whether `/v1/admin/*` is served at all (see `ApiConfig::admin`).
    pub admin_api: bool,
    /// Whether the configuration allows the web console at `/admin` (see
    /// `ApiConfig::web`). It is served only while the operator has opened
    /// it (see [`crate::ops::web_console`]), and so is the administration
    /// API then.
    pub web_console: bool,
}

/// What the API takes from the configuration.
#[derive(Debug, Clone, Default)]
pub struct ApiSettings {
    pub admin_api: bool,
    pub web_console: bool,
    pub client_ip_header: Option<axum::http::HeaderName>,
    pub trusted_proxies: Vec<crate::cidr::Cidr>,
    pub identity_providers: Vec<crate::config::IdentityProvider>,
}

impl AppState {
    pub fn new(
        store: Store,
        server_key: Arc<SecretIdentity>,
        relays: RelayDirectory,
        access_changed: Arc<Notify>,
        settings: ApiSettings,
    ) -> crate::error::Result<Self> {
        let ApiSettings {
            admin_api,
            web_console,
            client_ip_header,
            trusted_proxies,
            identity_providers,
        } = settings;
        Ok(Self {
            store,
            server_key,
            relays,
            admin_api,
            web_console,
            login_limiter: AttemptLimiter::new(10, Duration::from_secs(600)),
            address_limiter: AttemptLimiter::new(30, Duration::from_secs(600)),
            code_limiter: AttemptLimiter::new(10, Duration::from_secs(600)),
            global_code_limiter: AttemptLimiter::new(200, Duration::from_secs(600)),
            device_limiter: AttemptLimiter::new(20, Duration::from_secs(3600)),
            enroll_networks: crate::store::enroll::NetworkKey::random()?,
            client_ip_header,
            trusted_proxies: Arc::new(trusted_proxies),
            identity_providers: Arc::new(identity_providers),
            access_changed,
        })
    }
}

impl AppState {
    /// Whether `/v1/admin/*` exists right now: the configuration turns it
    /// on, and where it also allows the web console, both follow the time
    /// window the operator opened on the server.
    pub async fn admin_reachable(&self) -> Result<bool, Error> {
        if !self.admin_api {
            return Ok(false);
        }
        self.web_console_reachable_or(true).await
    }

    /// Whether the web console is served right now.
    pub async fn web_console_reachable(&self) -> Result<bool, Error> {
        if !self.admin_api {
            return Ok(false);
        }
        self.web_console_reachable_or(false).await
    }

    async fn web_console_reachable_or(&self, without_web: bool) -> Result<bool, Error> {
        if !self.web_console {
            return Ok(without_web);
        }
        self.store
            .call(|c| settings::web_console_open(c, unix_now()))
            .await
    }
}

type AppResult<T> = Result<T, ApiError>;
type Shared = State<Arc<AppState>>;

pub fn router(state: Arc<AppState>) -> Router {
    Router::new()
        .route("/v1/info", get(info))
        .route("/v1/auth/register", post(register))
        .route("/v1/auth/login", post(login))
        .route("/v1/auth/logout", post(logout))
        .route("/v1/auth/exchange", post(exchange))
        .route("/v1/auth/link", post(link_identity))
        .route("/v1/me/identities", get(list_identities))
        .route("/v1/me/identities/{provider}", delete(unlink_identity))
        .route("/v1/me", get(me).delete(delete_me))
        .route("/v1/devices", get(list_devices).post(register_device))
        .route("/v1/devices/challenge", post(device_challenge))
        .route("/v1/devices/{id}", delete(remove_device))
        .route("/v1/enroll/challenge", post(enroll_challenge))
        .route("/v1/enroll/start", post(enroll_start))
        .route("/v1/enroll/poll", post(enroll_poll))
        .route("/v1/enroll/approve", post(enroll_approve))
        .route("/v1/enroll/keys", post(create_enroll_key))
        .route("/v1/enroll/with-key", post(enroll_with_key))
        .route("/v1/node/sync", post(node_sync))
        .route("/v1/nodes", get(list_nodes))
        .route("/v1/nodes/{id}/grants", post(issue_grant))
        .route("/v1/nodes/{id}/shares", get(list_shares).post(share_node))
        .route("/v1/shares/{id}", delete(remove_share))
        .route(
            "/v1/admin/settings",
            get(get_settings).patch(patch_settings),
        )
        .route("/v1/admin/users", get(admin_users).post(admin_create_user))
        .route("/v1/admin/users/{id}", patch(admin_patch_user))
        .route("/v1/admin/edges", get(admin_edges).post(admin_invite_edge))
        .route(
            "/v1/admin/edges/{id}",
            patch(admin_patch_edge).delete(admin_remove_edge),
        )
        .route("/v1/edges/join", post(edge_join))
        .route("/v1/edge/admit", post(edge_admit))
        .route(
            "/v1/edge/heartbeat",
            post(edge_heartbeat).layer(DefaultBodyLimit::max(HEARTBEAT_BODY_LIMIT)),
        )
        .merge(family::routes())
        .merge(crate::admin_api::routes())
        .merge(crate::web::routes())
        .fallback(|| async { ApiError(Error::NotFound) })
        .layer(DefaultBodyLimit::max(64 * 1024))
        .layer(axum::middleware::from_fn(guard_request))
        .with_state(state)
}

/// Requests handled at once, and how long one may take (body included).
const MAX_IN_FLIGHT: usize = 1024;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

/// Bounds concurrent requests and their duration, so slow or stalled
/// clients cannot pile up (put a reverse proxy in front for header timeouts).
async fn guard_request(request: Request, next: axum::middleware::Next) -> Response {
    static IN_FLIGHT: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(MAX_IN_FLIGHT);
    let Ok(_permit) = IN_FLIGHT.try_acquire() else {
        return ApiError(Error::RateLimited).into_response();
    };
    match tokio::time::timeout(REQUEST_TIMEOUT, next.run(request)).await {
        Ok(response) => response,
        Err(_) => (StatusCode::REQUEST_TIMEOUT, "request timed out").into_response(),
    }
}

// ---------------------------------------------------------------- errors

#[derive(Debug)]
pub struct ApiError(pub Error);

impl From<Error> for ApiError {
    fn from(error: Error) -> Self {
        Self(error)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, code, message) = match &self.0 {
            Error::NotFound => (StatusCode::NOT_FOUND, "not_found", "not found".to_owned()),
            Error::Unauthorized => (
                StatusCode::UNAUTHORIZED,
                "unauthorized",
                "authentication required".to_owned(),
            ),
            Error::Forbidden(message) => (StatusCode::FORBIDDEN, "forbidden", message.clone()),
            Error::Conflict(message) => (StatusCode::CONFLICT, "conflict", message.clone()),
            Error::Invalid(message) => (StatusCode::BAD_REQUEST, "invalid", message.clone()),
            Error::RateLimited => (
                StatusCode::TOO_MANY_REQUESTS,
                "rate_limited",
                self.0.to_string(),
            ),
            // The code may well be right; it is the place it was typed in
            // that is not allowed to use it.
            Error::DifferentNetwork => (
                StatusCode::FORBIDDEN,
                "different_network",
                self.0.to_string(),
            ),
            Error::CodeUsed => (StatusCode::CONFLICT, "code_used", self.0.to_string()),
            Error::Db(_) | Error::Internal(_) => {
                error!(error = %self.0, "request failed");
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "internal",
                    "internal error".to_owned(),
                )
            }
        };
        let mut response = (
            status,
            Json(ErrorBody {
                error: code.to_owned(),
                message,
            }),
        )
            .into_response();
        if status == StatusCode::UNAUTHORIZED {
            response
                .headers_mut()
                .insert(header::WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
        }
        response
    }
}

/// `axum::Json` with errors in this API's format.
pub struct ApiJson<T>(pub T);

impl<S, T> FromRequest<S> for ApiJson<T>
where
    Json<T>: FromRequest<S, Rejection = JsonRejection>,
    S: Send + Sync,
{
    type Rejection = ApiError;

    async fn from_request(request: Request, state: &S) -> Result<Self, Self::Rejection> {
        match Json::<T>::from_request(request, state).await {
            Ok(Json(value)) => Ok(Self(value)),
            Err(rejection) => Err(Error::invalid(rejection.body_text()).into()),
        }
    }
}

// ------------------------------------------------------------- extractors

pub(crate) fn bearer<'a>(headers: &'a HeaderMap, prefix: &str) -> Option<&'a str> {
    headers
        .get(header::AUTHORIZATION)?
        .to_str()
        .ok()?
        .strip_prefix("Bearer ")
        .map(str::trim)
        .filter(|token| token.starts_with(prefix))
}

/// The client's address: the peer, or with `client_ip_header` set (behind a
/// reverse proxy) the last address in that header, which the proxy appended,
/// skipping addresses of the further proxies in `trusted_proxies`.
fn client_address(state: &AppState, headers: &HeaderMap, peer: SocketAddr) -> String {
    client_ip(state, headers, peer).to_string()
}

/// [`client_address`] as an address.
fn client_ip(state: &AppState, headers: &HeaderMap, peer: SocketAddr) -> IpAddr {
    let forwarded = state.client_ip_header.as_ref().and_then(|name| {
        let chain: Vec<IpAddr> = headers
            .get_all(name)
            .iter()
            .filter_map(|value| value.to_str().ok())
            .flat_map(|value| value.split(','))
            .filter_map(|part| part.trim().parse::<IpAddr>().ok())
            .collect();
        forwarded_client(&chain, &state.trusted_proxies)
    });
    forwarded.unwrap_or_else(|| peer.ip())
}

/// The last address of a forwarding chain that is not one of our own
/// proxies; when every address is one of them, the first.
fn forwarded_client(chain: &[IpAddr], trusted: &[crate::cidr::Cidr]) -> Option<IpAddr> {
    chain
        .iter()
        .rev()
        .find(|address| !trusted.iter().any(|range| range.contains(**address)))
        .or_else(|| chain.first())
        .copied()
}

/// The key under which code approvals of every account are counted.
const GLOBAL_CODE_FAILURES: &str = "*";

/// A signed-in person.
pub struct SessionUser(pub User);

impl FromRequestParts<Arc<AppState>> for SessionUser {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &Arc<AppState>,
    ) -> Result<Self, Self::Rejection> {
        let token = bearer(&parts.headers, "pcs_")
            .ok_or(Error::Unauthorized)?
            .to_owned();
        let user = state
            .store
            .call(move |c| sessions::user_for(c, &token, unix_now()))
            .await?
            .ok_or(Error::Unauthorized)?;
        Ok(Self(user))
    }
}

/// A signed-in administrator.
pub struct AdminUser(pub User);

impl FromRequestParts<Arc<AppState>> for AdminUser {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &Arc<AppState>,
    ) -> Result<Self, Self::Rejection> {
        // Switched off (or, with the web console, not opened right now),
        // the administration endpoints do not exist.
        if !state.admin_reachable().await? {
            return Err(Error::NotFound.into());
        }
        let SessionUser(user) = SessionUser::from_request_parts(parts, state).await?;
        if user.is_admin {
            Ok(Self(user))
        } else {
            Err(Error::forbidden("administrators only").into())
        }
    }
}

/// An enrolled home node whose owner is enabled.
pub struct NodeAuth {
    pub node: Device,
    pub owner: User,
}

impl FromRequestParts<Arc<AppState>> for NodeAuth {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &Arc<AppState>,
    ) -> Result<Self, Self::Rejection> {
        let token = bearer(&parts.headers, "pcn_")
            .ok_or(Error::Unauthorized)?
            .to_owned();
        let (node, owner) = state
            .store
            .call(move |c| ops::node_for_token(c, &token))
            .await?
            .ok_or(Error::Unauthorized)?;
        Ok(Self { node, owner })
    }
}

/// An edge relay that joined (enabled or not: a disabled edge still sends
/// heartbeats, to learn that it must drop everyone).
pub struct EdgeAuth(pub Edge);

impl FromRequestParts<Arc<AppState>> for EdgeAuth {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &Arc<AppState>,
    ) -> Result<Self, Self::Rejection> {
        let token = bearer(&parts.headers, "pce_")
            .ok_or(Error::Unauthorized)?
            .to_owned();
        let edge = state
            .store
            .call(move |c| edges::by_token(c, &token))
            .await?
            .ok_or(Error::Unauthorized)?;
        Ok(Self(edge))
    }
}

// ---------------------------------------------------------- server, auth

async fn info(State(state): Shared) -> AppResult<Json<ServerInfo>> {
    let own = state.relays.clone();
    let (current, relays, invites) = state
        .store
        .call(move |c| {
            let current = settings::load(c)?;
            let relays = ops::current_relays(c, &own, &current, unix_now())?;
            let invites = crate::store::channels::any_accepts_signups(c)?;
            Ok((current, relays, invites))
        })
        .await?;
    Ok(Json(ServerInfo {
        server_key: state.server_key.public(),
        version: env!("CARGO_PKG_VERSION").to_owned(),
        registration: current.registration,
        relays,
        invites,
    }))
}

/// Sign-up. While registration is closed only an invite code opens an
/// account; while it is open a code is optional and picks the channel.
async fn register(
    State(state): Shared,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    ApiJson(body): ApiJson<Credentials>,
) -> AppResult<Json<Session>> {
    let invite_code = body
        .invite_code
        .as_deref()
        .map(str::trim)
        .filter(|code| !code.is_empty())
        .map(str::to_owned);
    let mode = state.store.call(|c| settings::load(c)).await?.registration;
    if mode != RegistrationMode::Open && invite_code.is_none() {
        return Err(Error::forbidden("registration is closed on this server").into());
    }
    users::validate_username(&body.username)?;
    users::validate_password(&body.password)?;
    // Attempts count before the code is checked, so concurrent guesses
    // cannot all slip past the limits: per address, and for codes also
    // across every address together.
    state
        .address_limiter
        .attempt(&client_address(&state, &headers, peer))?;
    if let Some(code) = invite_code.clone() {
        state.global_code_limiter.attempt(GLOBAL_CODE_FAILURES)?;
        // A bad code is turned away before the password is hashed.
        state
            .store
            .call(move |c| ops::channels::check_invite(c, &code, unix_now()))
            .await?;
    }
    let hash = hash_password(body.password).await?;
    let (username, code) = (body.username, invite_code.clone());
    let session = state
        .store
        .call(move |c| ops::channels::sign_up(c, &username, &hash, code.as_deref(), unix_now()))
        .await?;
    if invite_code.is_some() {
        state.global_code_limiter.refund(GLOBAL_CODE_FAILURES);
    }
    Ok(Json(session))
}

async fn login(
    State(state): Shared,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    ApiJson(body): ApiJson<Credentials>,
) -> AppResult<Json<Session>> {
    // Malformed names cannot exist; refusing them early keeps junk out of
    // the limiters and saves a password hash.
    if users::validate_username(&body.username).is_err() || body.password.len() > 1024 {
        return Err(Error::Unauthorized.into());
    }
    // Attempts count before the password check, so concurrent guesses
    // cannot all slip past the limit.
    let address = client_address(&state, &headers, peer);
    state.address_limiter.attempt(&address)?;
    state.login_limiter.attempt(&body.username)?;
    let username = body.username.clone();
    let user = state
        .store
        .call(move |c| users::by_name(c, &username))
        .await?
        .filter(|user| !user.disabled);
    let stored = user.as_ref().map(|user| user.password_hash.clone());
    if !verify_password(body.password, stored).await? {
        return Err(Error::Unauthorized.into());
    }
    state.login_limiter.reset(&body.username);
    state.address_limiter.refund(&address);
    let user = user.ok_or(Error::Unauthorized)?;
    let session = state
        .store
        .call(move |c| ops::open_session(c, &user, unix_now()))
        .await?;
    Ok(Json(session))
}

/// Tickets may claim at most this lifetime.
const MAX_TICKET_LIFETIME_SECS: u64 = 900;

fn verified_ticket(
    state: &AppState,
    body: &TicketExchange,
) -> Result<(crate::config::IdentityProvider, TicketClaims), ApiError> {
    let provider = state
        .identity_providers
        .iter()
        .find(|provider| provider.id == body.provider)
        .cloned()
        .ok_or(Error::NotFound)?;
    let rules = TicketRules {
        key: &provider.public_key,
        issuer: provider.issuer(),
        audience: &provider.audience,
        max_lifetime_secs: MAX_TICKET_LIFETIME_SECS,
    };
    let claims = verify_ticket(&body.ticket, &rules, unix_now()).map_err(|error| {
        tracing::debug!(provider = %provider.id, %error, "ticket refused");
        Error::Unauthorized
    })?;
    Ok((provider, claims))
}

async fn exchange(
    State(state): Shared,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    ApiJson(body): ApiJson<TicketExchange>,
) -> AppResult<Json<Session>> {
    let address = client_address(&state, &headers, peer);
    state.address_limiter.attempt(&address)?;
    let (provider, claims) = verified_ticket(&state, &body)?;
    let session = state
        .store
        .call(move |c| ops::identities::exchange(c, &provider, &claims, unix_now()))
        .await?;
    state.address_limiter.refund(&address);
    state.access_changed.notify_one();
    Ok(Json(session))
}

async fn link_identity(
    State(state): Shared,
    SessionUser(user): SessionUser,
    ApiJson(body): ApiJson<TicketExchange>,
) -> AppResult<Json<LinkedIdentity>> {
    let (provider, claims) = verified_ticket(&state, &body)?;
    let linked = state
        .store
        .call(move |c| ops::identities::link(c, &user, &provider, &claims, unix_now()))
        .await?;
    state.access_changed.notify_one();
    Ok(Json(linked))
}

async fn list_identities(
    State(state): Shared,
    SessionUser(user): SessionUser,
) -> AppResult<Json<Vec<LinkedIdentity>>> {
    Ok(Json(
        state
            .store
            .call(move |c| crate::store::identities::list_for_user(c, &user.id))
            .await?,
    ))
}

async fn unlink_identity(
    State(state): Shared,
    SessionUser(user): SessionUser,
    Path(provider): Path<String>,
) -> AppResult<StatusCode> {
    state
        .store
        .call(move |c| {
            // An account made through a provider has no password: keep a way in.
            if user.password_hash == ops::identities::NO_PASSWORD
                && crate::store::identities::list_for_user(c, &user.id)?
                    .iter()
                    .all(|identity| identity.provider == provider)
            {
                return Err(Error::invalid(
                    "this is the only way into this account; link another identity first",
                ));
            }
            crate::store::identities::unlink(c, &user.id, &provider)?;
            crate::store::audit(c, unix_now(), Some(&user.id), "identity.unlink", &provider)
        })
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn logout(State(state): Shared, headers: HeaderMap) -> AppResult<StatusCode> {
    if let Some(token) = bearer(&headers, "pcs_").map(str::to_owned) {
        state
            .store
            .call(move |c| sessions::delete(c, &token))
            .await?;
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn me(State(state): Shared, SessionUser(user): SessionUser) -> AppResult<Json<UserView>> {
    let current = state.store.call(|c| settings::load(c)).await?;
    Ok(Json(ops::user_view(&current, &user)))
}

/// The signed-in person deletes their account (see [`ops::delete_account`]).
async fn delete_me(State(state): Shared, SessionUser(user): SessionUser) -> AppResult<StatusCode> {
    state
        .store
        .call(move |c| ops::delete_account(c, &user, unix_now()))
        .await?;
    // Relays drop the account's devices and nodes now, not at the next round.
    state.access_changed.notify_one();
    Ok(StatusCode::NO_CONTENT)
}

// ---------------------------------------------------------------- devices

async fn device_challenge(
    State(state): Shared,
    SessionUser(user): SessionUser,
) -> AppResult<Json<Challenge>> {
    let (challenge, expires_at) = state
        .store
        .call(move |c| {
            challenges::issue(c, ProofPurpose::RegisterDevice, Some(&user.id), unix_now())
        })
        .await?;
    Ok(Json(Challenge {
        challenge,
        expires_at,
    }))
}

async fn register_device(
    State(state): Shared,
    SessionUser(user): SessionUser,
    headers: HeaderMap,
    ApiJson(body): ApiJson<RegisterDevice>,
) -> AppResult<Json<DeviceView>> {
    let token = bearer(&headers, "pcs_")
        .ok_or(Error::Unauthorized)?
        .to_owned();
    state.device_limiter.attempt(&user.id)?;
    let device = state
        .store
        .call(move |c| {
            let view = ops::register_device(c, &user, &body, unix_now())?;
            crate::store::products::bind_device(c, &token, &view.id)?;
            sessions::remember_device(c, &token, &view.id)?;
            Ok(view)
        })
        .await?;
    Ok(Json(device))
}

async fn list_devices(
    State(state): Shared,
    SessionUser(user): SessionUser,
) -> AppResult<Json<Vec<DeviceView>>> {
    Ok(Json(
        state
            .store
            .call(move |c| ops::list_devices(c, &user))
            .await?,
    ))
}

async fn remove_device(
    State(state): Shared,
    SessionUser(user): SessionUser,
    Path(id): Path<String>,
) -> AppResult<StatusCode> {
    state
        .store
        .call(move |c| ops::remove_device(c, &user, &id, unix_now()))
        .await?;
    state.access_changed.notify_one();
    Ok(StatusCode::NO_CONTENT)
}

// ------------------------------------------------------------- enrollment

async fn enroll_challenge(State(state): Shared) -> AppResult<Json<Challenge>> {
    let (challenge, expires_at) = state
        .store
        .call(|c| challenges::issue(c, ProofPurpose::EnrollNode, None, unix_now()))
        .await?;
    Ok(Json(Challenge {
        challenge,
        expires_at,
    }))
}

async fn enroll_start(
    State(state): Shared,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    ApiJson(body): ApiJson<EnrollStart>,
) -> AppResult<Json<EnrollStarted>> {
    // The network the node is on, against which its short code is checked.
    let network = state.enroll_networks.tag(client_ip(&state, &headers, peer));
    Ok(Json(
        state
            .store
            .call(move |c| ops::enroll_start(c, &body, &network, unix_now()))
            .await?,
    ))
}

async fn enroll_poll(
    State(state): Shared,
    ApiJson(body): ApiJson<EnrollPoll>,
) -> AppResult<Json<EnrollPollResult>> {
    let key = state.server_key.clone();
    Ok(Json(
        state
            .store
            .call(move |c| {
                ops::enroll_poll(c, &key, &body.enroll_id, &body.poll_secret, unix_now())
            })
            .await?,
    ))
}

async fn enroll_approve(
    State(state): Shared,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    SessionUser(user): SessionUser,
    ApiJson(body): ApiJson<EnrollApprove>,
) -> AppResult<Json<DeviceView>> {
    // Short codes are short: neither one account, nor one address, nor
    // everyone together may sweep them. Attempts count before the lookup,
    // whatever the length of the code; only successes are given back.
    let ip = client_ip(&state, &headers, peer);
    let address = ip.to_string();
    let network = state.enroll_networks.tag(ip);
    state.code_limiter.attempt(&user.id)?;
    state.address_limiter.attempt(&address)?;
    state.global_code_limiter.attempt(GLOBAL_CODE_FAILURES)?;
    let user_id = user.id.clone();
    let result = state
        .store
        .call(move |c| ops::enroll_approve(c, &user, &body.user_code, &network, unix_now()))
        .await;
    if result.is_ok() {
        state.code_limiter.refund(&user_id);
        state.address_limiter.refund(&address);
        state.global_code_limiter.refund(GLOBAL_CODE_FAILURES);
    }
    Ok(Json(result?))
}

async fn create_enroll_key(
    State(state): Shared,
    SessionUser(user): SessionUser,
) -> AppResult<Json<EnrollKey>> {
    let (key, expires_at) = state
        .store
        .call(move |c| ops::create_enroll_key(c, &user, unix_now()))
        .await?;
    Ok(Json(EnrollKey { key, expires_at }))
}

async fn enroll_with_key(
    State(state): Shared,
    ApiJson(body): ApiJson<EnrollWithKey>,
) -> AppResult<Json<NodeCredentials>> {
    let key = state.server_key.clone();
    Ok(Json(
        state
            .store
            .call(move |c| ops::enroll_with_key(c, &key, &body, unix_now()))
            .await?,
    ))
}

// ------------------------------------------------------------------ nodes

async fn node_sync(
    State(state): Shared,
    auth: NodeAuth,
    ApiJson(body): ApiJson<NodeSync>,
) -> AppResult<Json<NodeSyncReply>> {
    let relays = state.relays.clone();
    Ok(Json(
        state
            .store
            .call(move |c| ops::node_sync(c, &relays, &auth.node, &auth.owner, &body, unix_now()))
            .await?,
    ))
}

async fn list_nodes(
    State(state): Shared,
    SessionUser(user): SessionUser,
    headers: HeaderMap,
) -> AppResult<Json<Vec<NodeView>>> {
    let token = bearer(&headers, "pcs_")
        .ok_or(Error::Unauthorized)?
        .to_owned();
    Ok(Json(
        state
            .store
            .call(move |c| {
                let device = sessions::device(c, &token)?;
                ops::list_nodes_for_device(c, &user, device.as_deref(), unix_now())
            })
            .await?,
    ))
}

async fn issue_grant(
    State(state): Shared,
    SessionUser(user): SessionUser,
    Path(node_id): Path<String>,
    headers: HeaderMap,
    ApiJson(body): ApiJson<GrantRequest>,
) -> AppResult<Json<GrantReply>> {
    let token = bearer(&headers, "pcs_")
        .ok_or(Error::Unauthorized)?
        .to_owned();
    let key = state.server_key.clone();
    let relays = state.relays.clone();
    Ok(Json(
        state
            .store
            .call(move |c| {
                ops::issue_session_grant(
                    c,
                    &key,
                    &relays,
                    &user,
                    &node_id,
                    &body,
                    (unix_now(), &token),
                )
            })
            .await?,
    ))
}

async fn list_shares(
    State(state): Shared,
    SessionUser(user): SessionUser,
    Path(node_id): Path<String>,
) -> AppResult<Json<Vec<ShareView>>> {
    Ok(Json(
        state
            .store
            .call(move |c| ops::list_shares(c, &user, &node_id))
            .await?,
    ))
}

async fn share_node(
    State(state): Shared,
    SessionUser(user): SessionUser,
    Path(node_id): Path<String>,
    ApiJson(body): ApiJson<ShareRequest>,
) -> AppResult<Json<ShareView>> {
    let share = state
        .store
        .call(move |c| ops::share_node(c, &user, &node_id, &body, unix_now()))
        .await?;
    state.access_changed.notify_one();
    Ok(Json(share))
}

async fn remove_share(
    State(state): Shared,
    SessionUser(user): SessionUser,
    Path(share_id): Path<String>,
) -> AppResult<StatusCode> {
    state
        .store
        .call(move |c| ops::remove_share(c, &user, &share_id, unix_now()))
        .await?;
    state.access_changed.notify_one();
    Ok(StatusCode::NO_CONTENT)
}

// ------------------------------------------------------------------ admin

async fn get_settings(State(state): Shared, _: AdminUser) -> AppResult<Json<Settings>> {
    Ok(Json(state.store.call(|c| settings::load(c)).await?))
}

async fn patch_settings(
    State(state): Shared,
    AdminUser(admin): AdminUser,
    ApiJson(body): ApiJson<SettingsPatch>,
) -> AppResult<Json<Settings>> {
    let updated = state
        .store
        .call(move |c| ops::update_settings(c, Some(&admin.id), &body, unix_now()))
        .await?;
    state.access_changed.notify_one();
    Ok(Json(updated))
}

async fn admin_users(State(state): Shared, _: AdminUser) -> AppResult<Json<Vec<AdminUserView>>> {
    let all = state.store.call(|c| users::list(c)).await?;
    Ok(Json(all.iter().map(User::admin_view).collect()))
}

async fn admin_create_user(
    State(state): Shared,
    AdminUser(admin): AdminUser,
    ApiJson(body): ApiJson<AdminCreateUser>,
) -> AppResult<Json<AdminUserView>> {
    users::validate_username(&body.username)?;
    users::validate_password(&body.password)?;
    let hash = hash_password(body.password).await?;
    let user = state
        .store
        .call(move |c| {
            let now = unix_now();
            let user = users::insert(c, &body.username, &hash, body.is_admin, now)?;
            crate::store::audit(c, now, Some(&admin.id), "user.create", &user.id)?;
            Ok(user)
        })
        .await?;
    Ok(Json(user.admin_view()))
}

async fn admin_edges(State(state): Shared, _: AdminUser) -> AppResult<Json<Vec<EdgeView>>> {
    Ok(Json(
        state
            .store
            .call(|c| ops::edges::list(c, unix_now()))
            .await?,
    ))
}

async fn admin_invite_edge(
    State(state): Shared,
    AdminUser(admin): AdminUser,
    ApiJson(body): ApiJson<EdgeInvite>,
) -> AppResult<Json<EdgeInviteReply>> {
    Ok(Json(
        state
            .store
            .call(move |c| ops::edges::invite(c, Some(&admin.id), &body, unix_now()))
            .await?,
    ))
}

async fn admin_patch_edge(
    State(state): Shared,
    AdminUser(admin): AdminUser,
    Path(edge_id): Path<String>,
    ApiJson(body): ApiJson<EdgePatch>,
) -> AppResult<Json<EdgeView>> {
    Ok(Json(
        state
            .store
            .call(move |c| ops::edges::patch(c, Some(&admin.id), &edge_id, &body, unix_now()))
            .await?,
    ))
}

async fn admin_remove_edge(
    State(state): Shared,
    AdminUser(admin): AdminUser,
    Path(edge_id): Path<String>,
) -> AppResult<StatusCode> {
    state
        .store
        .call(move |c| ops::edges::remove(c, Some(&admin.id), &edge_id, unix_now()))
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

// ------------------------------------------------------------------ edges

async fn edge_join(
    State(state): Shared,
    ApiJson(body): ApiJson<EdgeJoin>,
) -> AppResult<Json<EdgeCredentials>> {
    let server_key = state.server_key.public();
    Ok(Json(
        state
            .store
            .call(move |c| ops::edges::join(c, server_key, &body, unix_now()))
            .await?,
    ))
}

async fn edge_admit(
    State(state): Shared,
    EdgeAuth(edge): EdgeAuth,
    ApiJson(body): ApiJson<EdgeAdmit>,
) -> AppResult<Json<EdgeAdmitReply>> {
    let own = state.relays.clone();
    let allow = state
        .store
        .call(move |c| ops::edges::admit(c, &own, &edge, &body, unix_now()))
        .await?;
    Ok(Json(EdgeAdmitReply { allow }))
}

async fn edge_heartbeat(
    State(state): Shared,
    EdgeAuth(edge): EdgeAuth,
    ApiJson(body): ApiJson<EdgeHeartbeat>,
) -> AppResult<Json<EdgeHeartbeatReply>> {
    let own = state.relays.clone();
    Ok(Json(
        state
            .store
            .call(move |c| ops::edges::heartbeat(c, &own, &edge, &body, unix_now()))
            .await?,
    ))
}

async fn admin_patch_user(
    State(state): Shared,
    AdminUser(admin): AdminUser,
    Path(user_id): Path<String>,
    ApiJson(body): ApiJson<AdminUserPatch>,
) -> AppResult<Json<AdminUserView>> {
    let user = state
        .store
        .call(move |c| ops::patch_user(c, Some(&admin.id), &user_id, &body, unix_now()))
        .await?;
    state.access_changed.notify_one();
    Ok(Json(user.admin_view()))
}

#[cfg(test)]
mod forwarded_tests {
    use super::forwarded_client;
    use crate::cidr::Cidr;
    use std::net::IpAddr;

    fn ips(list: &[&str]) -> Vec<IpAddr> {
        list.iter().map(|ip| ip.parse().unwrap()).collect()
    }

    #[test]
    fn the_client_is_the_last_address_that_is_not_our_proxy() {
        let trusted: Vec<Cidr> = vec![
            "124.222.95.160/32".parse().unwrap(),
            "52.195.230.152/32".parse().unwrap(),
        ];
        // client, the regional proxy, the relay host; the outer proxy appended the last.
        let chain = ips(&["198.51.100.7", "124.222.95.160", "52.195.230.152"]);
        assert_eq!(
            forwarded_client(&chain, &trusted),
            Some("198.51.100.7".parse().unwrap())
        );
        // Without trusted proxies the last address counts, as before.
        assert_eq!(
            forwarded_client(&chain, &[]),
            Some("52.195.230.152".parse().unwrap())
        );
        // A client cannot hide behind addresses it writes itself: the proxy's
        // own entry comes after them.
        let spoofed = ips(&[
            "203.0.113.9",
            "198.51.100.7",
            "124.222.95.160",
            "52.195.230.152",
        ]);
        assert_eq!(
            forwarded_client(&spoofed, &trusted),
            Some("198.51.100.7".parse().unwrap())
        );
        // Only our proxies: the first address.
        assert_eq!(
            forwarded_client(&ips(&["124.222.95.160", "52.195.230.152"]), &trusted),
            Some("124.222.95.160".parse().unwrap())
        );
        assert_eq!(forwarded_client(&[], &trusted), None);
    }
}
