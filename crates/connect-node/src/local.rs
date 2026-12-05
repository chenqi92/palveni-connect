//! This machine's control socket, `<data_dir>/run/node.sock`, and the
//! client `paln` and the command line use to talk to a running node.
//!
//! The socket sits in a directory only the node's user can enter, is itself
//! readable by that user only, and every connection's peer is checked to be
//! that user or root: whoever gets in could read the node key anyway.

use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::Context as _;
use axum::serve::Listener;
use http_body_util::{BodyExt as _, Full};
use hyper::body::Bytes;
use hyper::{Method, Request, StatusCode};
use hyper_util::rt::TokioIo;
use serde::Serialize;
use serde::de::DeserializeOwned;
use tokio::net::{UnixListener, UnixStream};
use tracing::warn;

use crate::api::ApiErrorBody;

/// Where a node with this data directory listens.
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
        std::fs::create_dir_all(dir).with_context(|| format!("cannot create {}", dir.display()))?;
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
    let listener =
        UnixListener::bind(path).with_context(|| format!("cannot listen on {}", path.display()))?;
    set_mode(path, 0o600)?;
    Ok(listener)
}

/// The control socket, with the directory around it made private.
pub async fn bind_control(data_dir: &Path) -> anyhow::Result<PeerChecked> {
    let path = socket_path(data_dir);
    if let Some(run) = path.parent() {
        std::fs::create_dir_all(run).with_context(|| format!("cannot create {}", run.display()))?;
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
                    Ok(cred) => warn!(uid = cred.uid(), "refused a connection from another user"),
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
        let stream = match UnixStream::connect(&self.path).await {
            Ok(stream) => stream,
            Err(_) => return Err(LocalError::NotRunning(self.path.display().to_string())),
        };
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
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header("host", "localhost")
            .header("content-type", "application/json")
            .body(Full::new(payload))
            .map_err(|e| other(&e))?;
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
