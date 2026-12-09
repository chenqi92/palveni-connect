//! Serving the web page: over TCP (opened and closed as configured, only
//! to home-network sources) and through a NAS system's gateway socket.
//! See [`crate::web`] for who gets in.
//!
//! The page is four static files compiled into the binary, like the
//! control server's console. It loads nothing from elsewhere, runs no
//! inline code and puts every value on the page as text.

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

#[cfg(any(unix, test))]
use axum::body::Body;
use axum::extract::connect_info::{ConnectInfo, Connected};
use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, Uri, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::serve::{IncomingStream, Listener};
use axum::{Extension, Json, Router};
use palveni_connect_proto::time::unix_now;
use serde::{Deserialize, Serialize};
use tokio::net::{TcpListener, TcpStream};
use tokio_util::sync::CancellationToken;
use tracing::{debug, error, info, warn};

use crate::api::{self, Access, ApiErrorBody, ApiState};
use crate::config::WebConfig;
use crate::host::{NodeHost, WebView};
use crate::logs::PRIVATE_TARGET;
use crate::netinfo::is_local_network;
use crate::web::{self, AuthError, AuthFile, Listen, WebAuth, WebState};

const INDEX: &str = include_str!("../web/index.html");
const SCRIPT: &str = include_str!("../web/app.js");
const NODE_STYLES: &str = include_str!("../web/node.css");
const ICON: &str = include_str!("../web/icon.svg");

/// The header every request that changes something must carry: a page on
/// another site cannot add it without the browser asking first (and this
/// page never answers such questions).
pub const REQUEST_HEADER: &str = "x-palveni-request";

#[derive(Debug, Clone)]
enum Mode {
    /// TCP: a password and sessions; `Host` must be one this page answers to.
    Tcp { hosts: Vec<String> },
    /// A NAS gateway that checked its own sign-in.
    #[cfg_attr(not(unix), allow(dead_code))]
    Gateway,
}

#[derive(Clone)]
struct Page {
    auth: Arc<WebAuth>,
    mode: Mode,
}

/// The peer of a TCP connection, for counting sign-in attempts.
#[derive(Debug, Clone, Copy)]
pub struct Peer(pub SocketAddr);

impl Connected<IncomingStream<'_, Filtered>> for Peer {
    fn connect_info(stream: IncomingStream<'_, Filtered>) -> Self {
        Self(*stream.remote_addr())
    }
}

/// A TCP listener that drops connections from outside the home network
/// before reading anything from them.
pub struct Filtered {
    listener: TcpListener,
    allow_cgnat: bool,
}

impl Listener for Filtered {
    type Io = TcpStream;
    type Addr = SocketAddr;

    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        loop {
            match self.listener.accept().await {
                Ok((stream, peer)) if is_local_network(peer.ip(), self.allow_cgnat) => {
                    return (stream, peer);
                }
                Ok((_, peer)) => {
                    debug!(%peer, "web page: dropped a connection from outside the home network");
                }
                Err(error) => {
                    warn!(%error, "web page");
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
            }
        }
    }

    fn local_addr(&self) -> std::io::Result<Self::Addr> {
        self.listener.local_addr()
    }
}

fn json_error(status: StatusCode, code: &str, message: impl Into<String>) -> Response {
    (
        status,
        Json(ApiErrorBody {
            error: code.to_owned(),
            message: message.into(),
        }),
    )
        .into_response()
}

fn auth_error(error: &AuthError) -> Response {
    let status = match error {
        AuthError::Wrong => StatusCode::UNAUTHORIZED,
        AuthError::TooMany => StatusCode::TOO_MANY_REQUESTS,
        AuthError::SetupRequired | AuthError::AlreadySet => StatusCode::CONFLICT,
        AuthError::Invalid(_) => StatusCode::BAD_REQUEST,
        AuthError::Internal(_) => StatusCode::INTERNAL_SERVER_ERROR,
    };
    json_error(status, error.code(), error.to_string())
}

fn bearer(headers: &HeaderMap) -> Option<&str> {
    headers
        .get(header::AUTHORIZATION)?
        .to_str()
        .ok()?
        .strip_prefix("Bearer ")
        .map(str::trim)
}

fn host_header(headers: &HeaderMap) -> &str {
    headers
        .get(header::HOST)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("")
}

/// The host (and port) part of an `Origin` header.
fn origin_host(origin: &str) -> &str {
    origin
        .split_once("://")
        .map_or(origin, |(_, rest)| rest)
        .trim_end_matches('/')
}

/// Paths the page answers before anyone signs in.
fn public_path(path: &str) -> bool {
    !path.starts_with("/v1/") || path == "/v1/session" || path == "/v1/setup"
}

async fn guard(State(page): State<Page>, request: Request, next: Next) -> Response {
    let headers = request.headers();
    let path = request.uri().path().to_owned();
    match &page.mode {
        Mode::Tcp { hosts } => {
            if !web::host_allowed(host_header(headers), hosts) {
                return (
                    StatusCode::MISDIRECTED_REQUEST,
                    "This page answers to IP addresses, localhost and .local names. To open it \
                     by another name, list that name in [web] hosts in node.toml.",
                )
                    .into_response();
            }
            if !public_path(&path) && !bearer(headers).is_some_and(|token| page.auth.check(token)) {
                return json_error(StatusCode::UNAUTHORIZED, "signed_out", "sign in first");
            }
        }
        Mode::Gateway => {
            let admin = headers
                .get("x-trim-isadmin")
                .and_then(|value| value.to_str().ok())
                .is_some_and(|value| value.eq_ignore_ascii_case("true"));
            if !admin {
                return json_error(
                    StatusCode::FORBIDDEN,
                    "not_admin",
                    "only the NAS's administrators manage the node",
                );
            }
        }
    }
    if !matches!(*request.method(), Method::GET | Method::HEAD) {
        let marked = headers
            .get(REQUEST_HEADER)
            .is_some_and(|value| value.as_bytes() == b"1");
        let same_origin = headers
            .get(header::ORIGIN)
            .and_then(|value| value.to_str().ok())
            .is_none_or(|origin| origin_host(origin).eq_ignore_ascii_case(host_header(headers)));
        let cross_site = headers
            .get("sec-fetch-site")
            .is_some_and(|value| value.as_bytes() == b"cross-site");
        if !marked || !same_origin || cross_site {
            return json_error(
                StatusCode::FORBIDDEN,
                "cross_site",
                "requests that change something must come from this page",
            );
        }
    }
    let framing = matches!(page.mode, Mode::Gateway);
    let mut response = next.run(request).await;
    secure_headers(response.headers_mut(), framing);
    response
}

/// Only this origin, only these files, no inline code; framed only by the
/// NAS desktop a gateway page opens in.
fn secure_headers(headers: &mut HeaderMap, framed_by_nas: bool) {
    let csp = if framed_by_nas {
        "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' data:; \
         connect-src 'self'; font-src 'self'; frame-ancestors 'self'; base-uri 'none'; \
         form-action 'none'"
    } else {
        "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' data:; \
         connect-src 'self'; font-src 'self'; frame-ancestors 'none'; base-uri 'none'; \
         form-action 'none'"
    };
    for (name, value) in [
        (header::CONTENT_SECURITY_POLICY, csp),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::REFERRER_POLICY, "no-referrer"),
        (
            header::X_FRAME_OPTIONS,
            if framed_by_nas { "SAMEORIGIN" } else { "DENY" },
        ),
        (header::CACHE_CONTROL, "no-store"),
    ] {
        headers.insert(name, HeaderValue::from_static(value));
    }
    headers.insert(
        "permissions-policy",
        HeaderValue::from_static("camera=(), microphone=(), geolocation=(), payment=()"),
    );
}

fn file(content_type: &'static str, body: &'static str) -> Response {
    let mut response = (StatusCode::OK, body).into_response();
    response
        .headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    response
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionInfo {
    /// `tcp` or `gateway`.
    pub mode: String,
    pub setup_required: bool,
    pub signed_in: bool,
    /// The NAS user, through a gateway.
    pub user: Option<String>,
}

async fn session_info(State(page): State<Page>, headers: HeaderMap) -> Json<SessionInfo> {
    Json(match page.mode {
        Mode::Gateway => SessionInfo {
            mode: "gateway".into(),
            setup_required: false,
            signed_in: true,
            user: headers
                .get("x-trim-username")
                .and_then(|value| value.to_str().ok())
                .map(str::to_owned),
        },
        Mode::Tcp { .. } => SessionInfo {
            mode: "tcp".into(),
            setup_required: page.auth.setup_required(),
            signed_in: bearer(&headers).is_some_and(|token| page.auth.check(token)),
            user: None,
        },
    })
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SignIn {
    pub password: String,
    #[serde(default)]
    pub remember: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetUp {
    pub code: String,
    pub password: String,
    #[serde(default)]
    pub remember: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewPassword {
    pub current: String,
    pub password: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Token {
    pub token: String,
}

fn source(request_peer: Option<Extension<ConnectInfo<Peer>>>) -> Option<std::net::IpAddr> {
    request_peer.map(|Extension(ConnectInfo(Peer(addr)))| addr.ip())
}

fn tcp_only(page: &Page) -> Result<(), Response> {
    match page.mode {
        Mode::Tcp { .. } => Ok(()),
        Mode::Gateway => Err(json_error(
            StatusCode::NOT_FOUND,
            "not_found",
            "signed in through the NAS",
        )),
    }
}

async fn sign_in(
    State(page): State<Page>,
    peer: Option<Extension<ConnectInfo<Peer>>>,
    Json(body): Json<SignIn>,
) -> Response {
    if let Err(response) = tcp_only(&page) {
        return response;
    }
    match page
        .auth
        .sign_in(source(peer), &body.password, body.remember)
        .await
    {
        Ok(token) => Json(Token { token }).into_response(),
        Err(error) => auth_error(&error),
    }
}

async fn sign_out(State(page): State<Page>, headers: HeaderMap) -> StatusCode {
    if let Some(token) = bearer(&headers) {
        page.auth.sign_out(token);
    }
    StatusCode::NO_CONTENT
}

async fn set_up(
    State(page): State<Page>,
    peer: Option<Extension<ConnectInfo<Peer>>>,
    Json(body): Json<SetUp>,
) -> Response {
    if let Err(response) = tcp_only(&page) {
        return response;
    }
    match page
        .auth
        .set_up(source(peer), &body.code, &body.password, body.remember)
        .await
    {
        Ok(token) => {
            info!("the web page's password was set with a setup code");
            Json(Token { token }).into_response()
        }
        Err(error) => auth_error(&error),
    }
}

async fn change_password(
    State(page): State<Page>,
    peer: Option<Extension<ConnectInfo<Peer>>>,
    Json(body): Json<NewPassword>,
) -> Response {
    if let Err(response) = tcp_only(&page) {
        return response;
    }
    match page
        .auth
        .change_password(source(peer), &body.current, &body.password)
        .await
    {
        Ok(token) => {
            info!("the web page's password was changed; other sessions ended");
            Json(Token { token }).into_response()
        }
        Err(error) => auth_error(&error),
    }
}

/// The page and the management interface behind its checks.
fn page_router(host: NodeHost, auth: Arc<WebAuth>, mode: Mode) -> Router {
    let page = Page { auth, mode };
    let pages = Router::new()
        .route(
            "/",
            get(|| async { file("text/html; charset=utf-8", INDEX) }),
        )
        .route(
            "/index.html",
            get(|| async { file("text/html; charset=utf-8", INDEX) }),
        )
        .route(
            "/app.js",
            get(|| async { file("text/javascript; charset=utf-8", SCRIPT) }),
        )
        .route(
            "/app.css",
            get(|| async { file("text/css; charset=utf-8", palveni_connect_ui::WEB_STYLES) }),
        )
        .route(
            "/node.css",
            get(|| async { file("text/css; charset=utf-8", NODE_STYLES) }),
        )
        .route("/icon.svg", get(|| async { file("image/svg+xml", ICON) }))
        .route(
            "/v1/session",
            get(session_info).post(sign_in).delete(sign_out),
        )
        .route("/v1/setup", post(set_up))
        .route("/v1/password", post(change_password))
        .with_state(page.clone());
    pages
        .merge(api::routes(ApiState {
            host,
            access: Access::Web,
        }))
        .layer(middleware::from_fn_with_state(page, guard))
}

/// The router for a gateway that forwards `<prefix>/…`: the prefix comes
/// off before routing, and the bare prefix is sent to `<prefix>/` so the
/// page's relative links work.
#[cfg_attr(not(unix), allow(dead_code))]
fn strip_prefix(prefix: String) -> impl Fn(Request) -> Request + Clone {
    move |mut request: Request| {
        let path = request.uri().path();
        let rest = if path == prefix {
            Some("/__slash".to_owned())
        } else {
            path.strip_prefix(&prefix)
                .filter(|rest| rest.starts_with('/'))
                .map(str::to_owned)
        };
        if let Some(rest) = rest {
            let query = request
                .uri()
                .query()
                .map(|query| format!("?{query}"))
                .unwrap_or_default();
            if let Ok(uri) = format!("{rest}{query}").parse::<Uri>() {
                *request.uri_mut() = uri;
            }
        }
        request
    }
}

/// Serves the page to a NAS gateway on `socket` until `shutdown`.
#[cfg(unix)]
pub async fn serve_gateway(
    host: NodeHost,
    socket: PathBuf,
    prefix: String,
    shutdown: CancellationToken,
) -> anyhow::Result<()> {
    let listener = crate::local::bind_private(&socket).await?;
    let auth = Arc::new(WebAuth::new(&host.config().data_dir));
    let prefix = prefix.trim_end_matches('/').to_owned();
    let slash = format!("{prefix}/");
    let router = page_router(host, auth, Mode::Gateway).route(
        "/__slash",
        get(move || {
            let location = slash.clone();
            async move {
                Response::builder()
                    .status(StatusCode::PERMANENT_REDIRECT)
                    .header(header::LOCATION, location)
                    .body(Body::empty())
                    .unwrap_or_default()
            }
        }),
    );
    let service = tower::ServiceBuilder::new()
        .map_request(strip_prefix(prefix.clone()))
        .service(router);
    info!(socket = %socket.display(), %prefix, "web page served through the NAS gateway");
    axum::serve(listener, axum::ServiceExt::into_make_service(service))
        .with_graceful_shutdown(shutdown.cancelled_owned())
        .await?;
    let _ = std::fs::remove_file(&socket);
    Ok(())
}

/// NAS gateway Unix sockets are not supported on non-Unix platforms.
#[cfg(not(unix))]
pub async fn serve_gateway(
    _host: NodeHost,
    socket: PathBuf,
    _prefix: String,
    _shutdown: CancellationToken,
) -> anyhow::Result<()> {
    anyhow::bail!(
        "--gateway-socket ({}) is only supported on Unix platforms",
        socket.display()
    )
}

async fn serve_tcp(
    host: &NodeHost,
    auth: &Arc<WebAuth>,
    config: &WebConfig,
    stop: CancellationToken,
) -> anyhow::Result<Vec<String>> {
    let mut bound = Vec::new();
    for listen in config.listens()? {
        let required = matches!(listen, Listen::Addr(_));
        for (index, addr) in listen.binds().into_iter().enumerate() {
            let listener = match TcpListener::bind(addr).await {
                Ok(listener) => listener,
                // IPv6 is optional for `lan`.
                Err(error) if !required && index > 0 => {
                    debug!(%addr, %error, "web page: no IPv6");
                    continue;
                }
                Err(error) => return Err(anyhow::anyhow!("cannot listen on {addr}: {error}")),
            };
            let local = listener.local_addr()?;
            bound.push(local.to_string());
            let router = page_router(
                host.clone(),
                auth.clone(),
                Mode::Tcp {
                    hosts: config.hosts.clone(),
                },
            );
            let filtered = Filtered {
                listener,
                allow_cgnat: config.allow_cgnat,
            };
            let stop = stop.clone();
            tokio::spawn(async move {
                let served = axum::serve(
                    filtered,
                    router.into_make_service_with_connect_info::<Peer>(),
                )
                .with_graceful_shutdown(stop.cancelled_owned())
                .await;
                if let Err(error) = served {
                    error!(%error, "web page");
                }
            });
        }
    }
    Ok(bound)
}

/// Keeps the TCP page open while `[web] enabled` or opened for a while
/// (`web.json`), closed otherwise; reports it to the host.
pub async fn supervise(host: NodeHost, shutdown: CancellationToken, gateway: bool) {
    let config = host.config().web.clone();
    let data_dir = host.config().data_dir.clone();
    let auth = Arc::new(WebAuth::new(&data_dir));
    let configured: Vec<u16> = config
        .listens()
        .map(|listens| {
            listens
                .iter()
                .map(Listen::port)
                .filter(|port| *port != 0)
                .collect()
        })
        .unwrap_or_default();
    host.guard_ports(configured.clone());
    let mut open: Option<(CancellationToken, Vec<String>)> = None;
    let mut announced = false;
    let mut failed_at: Option<std::time::Instant> = None;
    loop {
        let state = WebState::load(&data_dir);
        let until = state.open_now(unix_now());
        let wanted = config.enabled || until.is_some();
        match (&open, wanted) {
            (None, true) if failed_at.is_none_or(|at| at.elapsed() > Duration::from_secs(30)) => {
                let stop = shutdown.child_token();
                match serve_tcp(&host, &auth, &config, stop.clone()).await {
                    Ok(bound) => {
                        info!(listening = ?bound, "web page open");
                        // The ports actually taken (a configured 0 picks one).
                        let mut ports = configured.clone();
                        ports.extend(
                            bound
                                .iter()
                                .filter_map(|addr| addr.parse::<SocketAddr>().ok())
                                .map(|addr| addr.port()),
                        );
                        ports.sort_unstable();
                        ports.dedup();
                        host.guard_ports(ports);
                        open = Some((stop, bound));
                        failed_at = None;
                    }
                    Err(error) => {
                        stop.cancel();
                        error!(error = %format!("{error:#}"), "the web page cannot open");
                        failed_at = Some(std::time::Instant::now());
                    }
                }
            }
            (Some(_), false) => {
                if let Some((stop, _)) = open.take() {
                    stop.cancel();
                }
                auth.sign_out_everyone();
                info!("web page closed");
            }
            _ => {}
        }
        if open.is_some() && !announced {
            announced = true;
            announce_setup_code(&data_dir);
        }
        let password_set = AuthFile::load(&data_dir)
            .map(|auth| auth.password_hash.is_some())
            .unwrap_or(false);
        host.set_web_view(WebView {
            enabled: config.enabled,
            open_until: until,
            listening: open
                .as_ref()
                .map(|(_, bound)| bound.clone())
                .unwrap_or_default(),
            password_set,
            gateway,
        });
        tokio::select! {
            () = shutdown.cancelled() => break,
            () = tokio::time::sleep(Duration::from_secs(1)) => {}
        }
    }
}

/// With the page open and no password yet, prints a fresh setup code to
/// standard output (a container's log): never to the log the page and
/// `paln` show, nor to the log file.
fn announce_setup_code(data_dir: &Path) {
    let Ok(auth) = AuthFile::load(data_dir) else {
        return;
    };
    if auth.password_hash.is_some() {
        return;
    }
    // A code someone just issued on this machine (paln, the command line)
    // stays valid: it is not replaced behind their back.
    if auth
        .setup_code_until
        .is_some_and(|until| until > unix_now())
    {
        info!(
            "the web page has no password yet; enter the setup code issued earlier, or get a new \
             one with `palveni-node web setup-code`"
        );
        return;
    }
    match web::issue_setup_code(data_dir) {
        Ok((code, _)) => info!(
            target: PRIVATE_TARGET,
            "web page setup code (valid 24 hours, works once): {code}  ·  or run `paln` › Web"
        ),
        Err(error) => warn!(error = %format!("{error:#}"), "cannot issue a setup code"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_gateway_prefix_comes_off() {
        let strip = strip_prefix("/app/palveninode".to_owned());
        let path = |uri: &str| {
            let request = Request::builder().uri(uri).body(Body::empty()).unwrap();
            strip(request).uri().to_string()
        };
        assert_eq!(path("/app/palveninode/v1/status"), "/v1/status");
        assert_eq!(path("/app/palveninode/v1/logs?after=3"), "/v1/logs?after=3");
        assert_eq!(path("/app/palveninode/"), "/");
        assert_eq!(path("/app/palveninode"), "/__slash");
        assert_eq!(path("/v1/status"), "/v1/status");
        assert_eq!(path("/app/palveninodex/v1"), "/app/palveninodex/v1");
    }

    #[test]
    fn the_page_puts_values_in_as_text_only() {
        // Through a NAS gateway the page shares the NAS desktop's origin:
        // nothing from the node may ever be parsed as HTML or code.
        for risky in [
            "innerHTML",
            "outerHTML",
            "insertAdjacentHTML",
            "document.write",
            "eval(",
            "new Function",
        ] {
            assert!(!SCRIPT.contains(risky), "{risky}");
        }
        assert!(!INDEX.contains("<script>") && INDEX.contains("src=\"app.js\""));
        // Relative links, so the page works under a gateway's prefix.
        assert!(!INDEX.contains("href=\"/") && !INDEX.contains("src=\"/"));
    }

    #[test]
    fn origins_compare_by_host() {
        assert_eq!(origin_host("http://192.168.1.10:7272"), "192.168.1.10:7272");
        assert_eq!(origin_host("https://nas.local/"), "nas.local");
        assert!(public_path("/"));
        assert!(public_path("/v1/session"));
        assert!(!public_path("/v1/status"));
        assert!(!public_path("/v1/password"));
    }
}
