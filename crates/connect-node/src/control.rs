//! The node's calls to the control server.

use std::time::Duration;

use palveni_connect_proto::api::{
    Challenge, EnrollPoll, EnrollPollResult, EnrollStart, EnrollStarted, EnrollWithKey, ErrorBody,
    NodeCredentials, NodeSync, NodeSyncReply, ServerInfo,
};
use serde::Serialize;
use serde::de::DeserializeOwned;

#[derive(Debug, thiserror::Error)]
pub enum ControlError {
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
    base: String,
}

impl ControlClient {
    pub fn new(control_url: &str) -> Result<Self, ControlError> {
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(30))
            .tcp_nodelay(true)
            .tcp_keepalive(Duration::from_secs(30))
            .user_agent(concat!("palveni-node/", env!("CARGO_PKG_VERSION")))
            .build()?;
        Ok(Self {
            http,
            base: control_url.trim_end_matches('/').to_owned(),
        })
    }

    async fn post<B: Serialize, R: DeserializeOwned>(
        &self,
        path: &str,
        body: &B,
        token: Option<&str>,
    ) -> Result<R, ControlError> {
        let mut request = self.http.post(format!("{}{path}", self.base)).json(body);
        if let Some(token) = token {
            request = request.bearer_auth(token);
        }
        let response = request.send().await?;
        let status = response.status();
        if status == reqwest::StatusCode::UNAUTHORIZED {
            return Err(ControlError::Unauthorized);
        }
        if !status.is_success() {
            let body = response.json::<ErrorBody>().await.ok();
            return Err(ControlError::Status {
                status: status.as_u16(),
                code: body.as_ref().map(|b| b.error.clone()).unwrap_or_default(),
                message: body.map(|b| b.message).unwrap_or_default(),
            });
        }
        Ok(response.json().await?)
    }

    pub async fn info(&self) -> Result<ServerInfo, ControlError> {
        let response = self
            .http
            .get(format!("{}/v1/info", self.base))
            .send()
            .await?;
        let status = response.status();
        if status == reqwest::StatusCode::UNAUTHORIZED {
            return Err(ControlError::Unauthorized);
        }
        if !status.is_success() {
            let body = response.json::<ErrorBody>().await.ok();
            return Err(ControlError::Status {
                status: status.as_u16(),
                code: body.as_ref().map(|b| b.error.clone()).unwrap_or_default(),
                message: body.map(|b| b.message).unwrap_or_default(),
            });
        }
        Ok(response.json().await?)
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
}
