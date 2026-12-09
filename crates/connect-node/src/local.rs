//! This machine's control socket, `<data_dir>/run/node.sock` on Unix (or
//! `<data_dir>/run/node.control` over authenticated `127.0.0.1` loopback on
//! Windows), and the client `paln` and the command line use to talk to a
//! running node.
//!
//! On Unix, the socket sits in a directory only the node's user can enter, is
//! itself readable by that user only, and every connection's peer is checked
//! to be that user or root. On Windows, an exclusive lock file prevents two
//! nodes from sharing one data directory, and a 256-bit per-run secret stored
//! in the user's data directory authenticates every local control request.

use std::path::{Path, PathBuf};
use std::time::Duration;

use http_body_util::{BodyExt as _, Full};
use hyper::body::Bytes;
use hyper::{Method, Request, StatusCode};
use hyper_util::rt::TokioIo;
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::api::ApiErrorBody;

#[cfg(unix)]
mod imp {
    use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
    use std::path::{Path, PathBuf};
    use std::time::Duration;

    use anyhow::Context as _;
    use axum::Router;
    use axum::serve::Listener;
    use tokio::net::{UnixListener, UnixStream};
    use tracing::warn;

    pub fn socket_path(data_dir: &Path) -> PathBuf {
        data_dir.join("run").join("node.sock")
    }

    fn set_mode(path: &Path, mode: u32) -> std::io::Result<()> {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
    }

    /// Binds a Unix socket at `path` with mode 0600, after making sure no other
    /// node answers there (a stale socket file from a crash is replaced).
    pub async fn bind_private(path: &Path) -> anyhow::Result<UnixListener> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)
                .with_context(|| format!("cannot create {}", dir.display()))?;
        }
        if path.exists() {
            if UnixStream::connect(path).await.is_ok() {
                anyhow::bail!(
                    "another palveni-node already runs with this data directory ({} answers)",
                    path.display()
                );
            }
            std::fs::remove_file(path)
                .with_context(|| format!("cannot remove the stale {}", path.display()))?;
        }
        let listener = UnixListener::bind(path)
            .with_context(|| format!("cannot listen on {}", path.display()))?;
        set_mode(path, 0o600)?;
        Ok(listener)
    }

    /// The control socket, with the directory around it made private.
    pub async fn bind_control(data_dir: &Path) -> anyhow::Result<PeerChecked> {
        let path = socket_path(data_dir);
        if let Some(run) = path.parent() {
            std::fs::create_dir_all(run)
                .with_context(|| format!("cannot create {}", run.display()))?;
            set_mode(run, 0o700)?;
        }
        // The data directory holds the node key: keep others out of it.
        if let Ok(meta) = std::fs::metadata(data_dir)
            && meta.permissions().mode() & 0o077 != 0
            && let Err(error) = set_mode(data_dir, 0o700)
        {
            warn!(%error, dir = %data_dir.display(), "cannot make the data directory private");
        }
        let listener = bind_private(&path).await?;
        let uid = std::fs::metadata(&path)?.uid();
        Ok(PeerChecked { listener, uid })
    }

    pub fn protect(_control: &PeerChecked, router: Router) -> Router {
        router
    }

    /// Accepts connections from the socket's owner and root only.
    pub struct PeerChecked {
        listener: UnixListener,
        uid: u32,
    }

    impl Listener for PeerChecked {
        type Io = UnixStream;
        type Addr = tokio::net::unix::SocketAddr;

        async fn accept(&mut self) -> (Self::Io, Self::Addr) {
            loop {
                match self.listener.accept().await {
                    Ok((stream, addr)) => match stream.peer_cred() {
                        Ok(cred) if cred.uid() == self.uid || cred.uid() == 0 => {
                            return (stream, addr);
                        }
                        Ok(cred) => {
                            warn!(uid = cred.uid(), "refused a connection from another user")
                        }
                        Err(error) => warn!(%error, "cannot tell who connected; refused"),
                    },
                    Err(error) => {
                        warn!(%error, "control socket");
                        tokio::time::sleep(Duration::from_millis(50)).await;
                    }
                }
            }
        }

        fn local_addr(&self) -> std::io::Result<Self::Addr> {
            self.listener.local_addr()
        }
    }

    pub(super) async fn connect_control(
        path: &Path,
    ) -> Result<(UnixStream, Option<String>), super::LocalError> {
        UnixStream::connect(path)
            .await
            .map(|stream| (stream, None))
            .map_err(|_| super::LocalError::NotRunning(path.display().to_string()))
    }
}

#[cfg(not(unix))]
mod imp {
    use std::fs::{File, OpenOptions};
    use std::net::{Ipv4Addr, SocketAddr};
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::time::Duration;

    use anyhow::Context as _;
    use axum::extract::Request;
    use axum::http::StatusCode;
    use axum::middleware::{self, Next};
    use axum::response::{IntoResponse, Response};
    use axum::serve::Listener;
    use axum::{Json, Router};
    use tokio::net::{TcpListener, TcpStream};
    use tracing::warn;

    use crate::api::ApiErrorBody;

    pub(super) const TOKEN_HEADER: &str = "x-palveni-local-token";

    pub fn socket_path(data_dir: &Path) -> PathBuf {
        data_dir.join("run").join("node.control")
    }

    fn lock_file_path(data_dir: &Path) -> PathBuf {
        data_dir.join("run").join("node.lock")
    }

    fn open_exclusive_lock(path: &Path) -> anyhow::Result<File> {
        let mut options = OpenOptions::new();
        options.read(true).write(true).create(true).truncate(false);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt as _;
            options.share_mode(0);
        }
        options.open(path).map_err(|_| {
            anyhow::anyhow!(
                "another palveni-node already runs with this data directory ({} is locked)",
                path.display()
            )
        })
    }

    pub async fn bind_control(data_dir: &Path) -> anyhow::Result<PeerChecked> {
        let path = socket_path(data_dir);
        if let Some(run) = path.parent() {
            std::fs::create_dir_all(run)
                .with_context(|| format!("cannot create {}", run.display()))?;
        }
        let lock_file = open_exclusive_lock(&lock_file_path(data_dir))?;
        let mut secret = [0u8; 32];
        getrandom::fill(&mut secret)
            .map_err(|error| anyhow::anyhow!("cannot generate control token: {error}"))?;
        let token = hex::encode(secret);
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .await
            .context("cannot listen on 127.0.0.1:0")?;
        let addr = listener.local_addr()?;
        let contents = format!("{addr} {token}\n");
        palveni_connect_proto::write_private_file(&path, contents.as_bytes())
            .with_context(|| format!("cannot write {}", path.display()))?;
        Ok(PeerChecked {
            listener,
            token,
            _lock: lock_file,
        })
    }

    fn tokens_match(given: &[u8], expected: &[u8]) -> bool {
        if given.len() != expected.len() {
            return false;
        }
        let mut diff = 0u8;
        for (&a, &b) in given.iter().zip(expected.iter()) {
            diff |= a ^ b;
        }
        diff == 0
    }

    pub fn protect(control: &PeerChecked, router: Router) -> Router {
        let expected: Arc<[u8]> = Arc::from(control.token.as_bytes().to_vec());
        router.layer(middleware::from_fn(move |request: Request, next: Next| {
            let expected = Arc::clone(&expected);
            async move {
                let authorized = request
                    .headers()
                    .get(TOKEN_HEADER)
                    .is_some_and(|value| tokens_match(value.as_bytes(), &expected));
                if !authorized {
                    let response: Response = (
                        StatusCode::FORBIDDEN,
                        Json(ApiErrorBody {
                            error: "forbidden".to_owned(),
                            message: "invalid local control token".to_owned(),
                        }),
                    )
                        .into_response();
                    return response;
                }
                next.run(request).await
            }
        }))
    }

    pub struct PeerChecked {
        listener: TcpListener,
        token: String,
        _lock: File,
    }

    impl Listener for PeerChecked {
        type Io = TcpStream;
        type Addr = SocketAddr;

        async fn accept(&mut self) -> (Self::Io, Self::Addr) {
            loop {
                match self.listener.accept().await {
                    Ok((stream, addr)) if addr.ip().is_loopback() => return (stream, addr),
                    Ok((_, addr)) => {
                        warn!(%addr, "refused a non-loopback control connection");
                    }
                    Err(error) => {
                        warn!(%error, "control socket");
                        tokio::time::sleep(Duration::from_millis(50)).await;
                    }
                }
            }
        }

        fn local_addr(&self) -> std::io::Result<Self::Addr> {
            self.listener.local_addr()
        }
    }

    pub(super) async fn connect_control(
        path: &Path,
    ) -> Result<(TcpStream, Option<String>), super::LocalError> {
        let not_running = || super::LocalError::NotRunning(path.display().to_string());
        let text = std::fs::read_to_string(path).map_err(|_| not_running())?;
        let mut parts = text.split_whitespace();
        let addr: SocketAddr = parts
            .next()
            .and_then(|raw| raw.parse().ok())
            .filter(|addr: &SocketAddr| addr.ip().is_loopback())
            .ok_or_else(not_running)?;
        let token = parts
            .next()
            .filter(|s| !s.is_empty())
            .ok_or_else(not_running)?;
        let stream = TcpStream::connect(addr).await.map_err(|_| not_running())?;
        let _ = stream.set_nodelay(true);
        Ok((stream, Some(token.to_owned())))
    }
}

#[cfg(unix)]
pub use imp::bind_private;
pub use imp::{PeerChecked, bind_control, protect, socket_path};

/// Why a request to a running node failed.
#[derive(Debug, thiserror::Error)]
pub enum LocalError {
    /// Nothing answers: the node is not running (or another user runs it).
    #[error("the node is not running here (no answer on {0})")]
    NotRunning(String),
    #[error("{message}")]
    Api {
        status: u16,
        code: String,
        message: String,
    },
    #[error("{0}")]
    Other(String),
}

impl LocalError {
    pub fn code(&self) -> &str {
        match self {
            Self::NotRunning(_) => "not_running",
            Self::Api { code, .. } => code,
            Self::Other(_) => "other",
        }
    }
}

/// Talks to the node running with a data directory.
#[derive(Debug, Clone)]
pub struct LocalClient {
    path: PathBuf,
}

impl LocalClient {
    pub fn new(data_dir: &Path) -> Self {
        Self {
            path: socket_path(data_dir),
        }
    }

    pub async fn call<B: Serialize, T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        body: Option<&B>,
    ) -> Result<T, LocalError> {
        let bytes = self.call_raw(method, path, body).await?;
        let bytes = if bytes.is_empty() {
            Bytes::from_static(b"null")
        } else {
            bytes
        };
        serde_json::from_slice(&bytes).map_err(|error| LocalError::Other(error.to_string()))
    }

    async fn call_raw<B: Serialize>(
        &self,
        method: Method,
        path: &str,
        body: Option<&B>,
    ) -> Result<Bytes, LocalError> {
        let other = |error: &dyn std::fmt::Display| LocalError::Other(error.to_string());
        let (stream, token) = imp::connect_control(&self.path).await?;
        let (mut sender, connection) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
            .await
            .map_err(|e| other(&e))?;
        tokio::spawn(async move {
            let _ = connection.await;
        });
        let payload = match body {
            Some(body) => Bytes::from(serde_json::to_vec(body).map_err(|e| other(&e))?),
            None => Bytes::new(),
        };
        let mut builder = Request::builder()
            .method(method)
            .uri(path)
            .header("host", "localhost")
            .header("content-type", "application/json");
        #[cfg(not(unix))]
        if let Some(token) = token.as_deref() {
            builder = builder.header(imp::TOKEN_HEADER, token);
        }
        #[cfg(unix)]
        let _ = (token, &mut builder);
        let request = builder.body(Full::new(payload)).map_err(|e| other(&e))?;
        let response = tokio::time::timeout(Duration::from_secs(60), sender.send_request(request))
            .await
            .map_err(|_| LocalError::Other("the node did not answer in time".into()))?
            .map_err(|e| other(&e))?;
        let status = response.status();
        let bytes = response
            .into_body()
            .collect()
            .await
            .map_err(|e| other(&e))?
            .to_bytes();
        if status.is_success() {
            return Ok(bytes);
        }
        let body: Option<ApiErrorBody> = serde_json::from_slice(&bytes).ok();
        Err(LocalError::Api {
            status: status.as_u16(),
            code: body.as_ref().map_or_else(
                || status_code_name(status).to_owned(),
                |body| body.error.clone(),
            ),
            message: body.map_or_else(|| status.to_string(), |body| body.message),
        })
    }

    pub async fn get<T: DeserializeOwned>(&self, path: &str) -> Result<T, LocalError> {
        self.call::<(), T>(Method::GET, path, None).await
    }

    /// Whether a node answers.
    pub async fn running(&self) -> bool {
        self.get::<serde_json::Value>("/v1/status").await.is_ok()
    }
}

fn status_code_name(status: StatusCode) -> &'static str {
    match status {
        StatusCode::NOT_FOUND => "not_found",
        StatusCode::FORBIDDEN => "forbidden",
        _ => "error",
    }
}
