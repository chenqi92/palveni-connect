//! The node's calls to the control server.

use palveni_connect_proto::routing::{READ_TIMEOUT, Routes};
use std::sync::Arc;
use std::time::Duration;

use palveni_connect_proto::api::{
    Challenge, EnrollPoll, EnrollPollResult, EnrollStart, EnrollStarted, EnrollWithKey, ErrorBody,
    NodeCredentials, NodeSync, NodeSyncReply, ServerInfo,
};
#[cfg(feature = "cli")]
use palveni_connect_proto::family::{Approval, NodeInvitation};
use serde::Serialize;
use serde::de::DeserializeOwned;

#[derive(Debug, thiserror::Error)]
pub enum ControlError {
    #[error("unexpected response from the control server")]
    UnexpectedResponse,
    #[cfg(feature = "cli")]
    #[error("invalid sharing request id")]
    InvalidInvitation,
    #[error("no verified control entry is reachable")]
    Unreachable,
    /// The node token was refused: the node was removed or its owner disabled.
    #[error("the control server does not accept this node")]
    Unauthorized,
    #[error("the control server answered {status} ({code}): {message}")]
    Status {
        status: u16,
        code: String,
        message: String,
    },
    #[error("cannot reach the control server: {0}")]
    Transport(#[from] reqwest::Error),
}

#[derive(Debug, Clone)]
pub struct ControlClient {
    http: reqwest::Client,
    routes: Arc<Routes>,
}

impl ControlClient {
    pub fn new(control_url: &str) -> Result<Self, ControlError> {
        let routes = Routes::new(control_url, &[]);
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(if routes.multiple() { 5 } else { 10 }))
            .timeout(Duration::from_secs(30))
            .tcp_nodelay(true)
            .tcp_keepalive(Duration::from_secs(30))
            .user_agent(concat!("palveni-node/", env!("CARGO_PKG_VERSION")))
            .build()?;
        Ok(Self {
            http,
            routes: Arc::new(routes),
        })
    }

    pub(crate) fn network_changed(&self) {
        self.routes.invalidate();
    }

    async fn post<B: Serialize, R: DeserializeOwned>(
        &self,
        path: &str,
        body: &B,
        token: Option<&str>,
    ) -> Result<R, ControlError> {
        self.request(path, Some(body), token).await
    }

    pub async fn info(&self) -> Result<ServerInfo, ControlError> {
        self.request::<(), _>("/v1/info", None, None).await
    }

    async fn request<B: Serialize, R: DeserializeOwned>(
        &self,
        path: &str,
        body: Option<&B>,
        token: Option<&str>,
    ) -> Result<R, ControlError> {
        self.send(path, body, token)
            .await?
            .ok_or(ControlError::UnexpectedResponse)
    }

    async fn send<B: Serialize, R: DeserializeOwned>(
        &self,
        path: &str,
        body: Option<&B>,
        token: Option<&str>,
    ) -> Result<Option<R>, ControlError> {
        let probe = |url: String| {
            let http = self.http.clone();
            async move {
                http.get(format!("{url}/v1/info"))
                    .send()
                    .await
                    .ok()?
                    .error_for_status()
                    .ok()?
                    .json::<ServerInfo>()
                    .await
                    .ok()
            }
        };
        let mut address = self
            .routes
            .select(probe)
            .await
            .ok_or(ControlError::Unreachable)?;
        // Sync carries a snapshot and a revocation cursor. Repeating the same
        // snapshot is safe, unlike claiming a one-time enrollment key.
        let repeatable = body.is_none() || path == "/v1/node/sync";
        let mut retry = self.routes.multiple();
        loop {
            let url = format!("{address}{path}");
            let mut request = match body {
                Some(body) => self.http.post(url).json(body),
                None => self.http.get(url),
            };
            if let Some(token) = token {
                request = request.bearer_auth(token);
            }
            if retry && repeatable {
                request = request.timeout(READ_TIMEOUT);
            }
            let failure = match request.send().await {
                Ok(response) if response.status() == reqwest::StatusCode::NO_CONTENT => {
                    return Ok(None);
                }
                Ok(response) if response.status().is_success() => match response.json().await {
                    Ok(reply) => return Ok(Some(reply)),
                    Err(error) if repeatable => ControlError::Transport(error),
                    Err(error) => return Err(error.into()),
                },
                Ok(response) if response.status() == reqwest::StatusCode::UNAUTHORIZED => {
                    return Err(ControlError::Unauthorized);
                }
                Ok(response) => {
                    let status = response.status().as_u16();
                    if !matches!(status,502..=504 | 520..=524) || !repeatable || !retry {
                        if status >= 500 {
                            self.routes.invalidate();
                        }
                        let body = response.json::<ErrorBody>().await.ok();
                        return Err(ControlError::Status {
                            status,
                            code: body.as_ref().map(|b| b.error.clone()).unwrap_or_default(),
                            message: body.map(|b| b.message).unwrap_or_default(),
                        });
                    }
                    ControlError::Unreachable
                }
                Err(error) if error.is_connect() || repeatable => ControlError::Transport(error),
                Err(error) => {
                    self.routes.invalidate();
                    return Err(error.into());
                }
            };
            if retry && let Some(next) = self.routes.next(address, probe).await {
                address = next;
                retry = false;
            } else {
                self.routes.invalidate();
                return Err(failure);
            }
        }
    }

    pub async fn enroll_challenge(&self) -> Result<Challenge, ControlError> {
        self.post("/v1/enroll/challenge", &serde_json::json!({}), None)
            .await
    }

    pub async fn enroll_start(&self, body: &EnrollStart) -> Result<EnrollStarted, ControlError> {
        self.post("/v1/enroll/start", body, None).await
    }

    pub async fn enroll_poll(&self, body: &EnrollPoll) -> Result<EnrollPollResult, ControlError> {
        self.post("/v1/enroll/poll", body, None).await
    }

    pub async fn enroll_with_key(
        &self,
        body: &EnrollWithKey,
    ) -> Result<NodeCredentials, ControlError> {
        self.post("/v1/enroll/with-key", body, None).await
    }

    pub async fn sync(&self, token: &str, body: &NodeSync) -> Result<NodeSyncReply, ControlError> {
        self.post("/v1/node/sync", body, Some(token)).await
    }

    #[cfg(feature = "cli")]
    pub async fn invitations(&self, token: &str) -> Result<Vec<NodeInvitation>, ControlError> {
        self.request::<(), _>("/v1/node/family/invites", None, Some(token))
            .await
    }

    #[cfg(feature = "cli")]
    pub async fn approve_invitation(
        &self,
        token: &str,
        id: &str,
        certificate: String,
    ) -> Result<(), ControlError> {
        if id.is_empty()
            || id.len() > 128
            || !id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        {
            return Err(ControlError::InvalidInvitation);
        }
        let path = format!("/v1/node/family/invites/{id}/approve");
        let approval = Approval {
            certificate: Some(certificate),
        };
        match self
            .send::<_, ()>(&path, Some(&approval), Some(token))
            .await?
        {
            None => Ok(()),
            Some(()) => Err(ControlError::UnexpectedResponse),
        }
    }
}
