//! The control server's account API, as the apps use it.

use palveni_connect_proto::routing::{READ_TIMEOUT, Routes};
use std::sync::{Arc, PoisonError, RwLock};
use std::time::Duration;

use palveni_connect_proto::api::{
    AdminCreateUser, AdminUserPatch, AdminUserView, Challenge, ChannelCreate, ChannelPatch,
    ChannelView, Credentials, DeviceView, EdgeInvite, EdgeInviteReply, EdgePatch, EdgeView,
    EnrollApprove, EnrollKey, ErrorBody, GrantReply, GrantRequest, InviteCreate, InviteCreated,
    InviteView, LinkedIdentity, NodeView, RegisterDevice, ServerInfo, Session, Settings,
    SettingsPatch, ShareRequest, ShareView, TicketExchange, UserView,
};
use palveni_connect_proto::enroll_code::EnrollCode;
use palveni_connect_proto::family::{
    Approval, Claim, ClaimRequest, Family, InviteCode, InviteRequest,
};
use palveni_connect_proto::proof::{ProofPurpose, sign_proof};
use palveni_connect_proto::{EndpointKey, SecretIdentity};
use reqwest::Method;
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::error::ClientError;

/// HTTP client for one control server. Cheap to clone; clones share the session.
#[derive(Debug, Clone)]
pub struct ControlApi {
    http: Arc<RwLock<reqwest::Client>>,
    routes: Arc<Routes>,
    session: Arc<RwLock<Option<String>>>,
}

fn check_id(id: &str) -> Result<&str, ClientError> {
    if !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        Ok(id)
    } else {
        Err(ClientError::Invalid(format!("`{id}` is not a valid id")))
    }
}

/// `https://…`, or `http://` to a loopback host (local testing). Sessions,
/// passwords and grants travel over this connection.
pub fn secure_or_loopback(url: &str) -> bool {
    if url.starts_with("https://") {
        return true;
    }
    let Some(rest) = url.strip_prefix("http://") else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host = match authority.strip_prefix('[') {
        Some(bracketed) => bracketed.split(']').next().unwrap_or_default(),
        None => authority
            .rsplit_once(':')
            .map_or(authority, |(host, _)| host),
    };
    host == "localhost"
        || host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
}

fn build_http_client(connect_timeout: u64) -> Result<reqwest::Client, ClientError> {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(connect_timeout))
        .timeout(Duration::from_secs(30))
        .tcp_nodelay(true)
        .tcp_keepalive(Duration::from_secs(30))
        .user_agent(concat!(
            "palveni-connect-client/",
            env!("CARGO_PKG_VERSION")
        ))
        .build()
        .map_err(ClientError::transport)
}

impl ControlApi {
    pub fn new(base_url: &str) -> Result<Self, ClientError> {
        Self::with_alternates(base_url, &[])
    }

    /// One control server reached at `base_url` or, when that cannot be
    /// reached, at one of `alternates` (other entries to the same server,
    /// such as one reachable from a network where the main address is not).
    /// Only list addresses of the same server: the session goes to them too.
    /// The official service uses its own pinned entry list.
    /// Reads and short-lived grant requests may retry on transient failures.
    /// For other writes only a failure to establish a connection is safe.
    pub fn with_alternates(base_url: &str, alternates: &[String]) -> Result<Self, ClientError> {
        for url in std::iter::once(base_url).chain(alternates.iter().map(String::as_str)) {
            if !secure_or_loopback(url) {
                return Err(ClientError::Invalid(
                    "the control server must be reached over https://".into(),
                ));
            }
        }
        let routes = Routes::new(base_url, alternates);
        let http = build_http_client(if routes.multiple() { 5 } else { 10 })?;
        Ok(Self {
            http: Arc::new(RwLock::new(http)),
            routes: Arc::new(routes),
            session: Arc::new(RwLock::new(None)),
        })
    }

    /// Drops pooled HTTP keep-alive connections so requests after a network
    /// switch open fresh sockets instead of stalling on a dead local IP.
    pub fn reset_connections(&self) {
        self.routes.invalidate();
        let connect_timeout = if self.routes.multiple() { 5 } else { 10 };
        if let Ok(fresh) = build_http_client(connect_timeout) {
            *self.http.write().unwrap_or_else(PoisonError::into_inner) = fresh;
        }
    }

    /// The address requests go to right now (it changes after a failover).
    pub fn current_url(&self) -> &str {
        self.routes.current()
    }

    /// Several addresses of the same control server (for example on different
    /// networks): asks all of them at once and keeps the
    /// first that answers with the expected server key. With `expected` unset
    /// the first answer wins, so pass the key pinned at sign-in when you have it.
    pub async fn fastest(
        base_urls: &[String],
        expected: Option<EndpointKey>,
    ) -> Result<(Self, ServerInfo), ClientError> {
        let mut probes = tokio::task::JoinSet::new();
        for url in base_urls {
            let api = Self::new(url)?;
            probes.spawn(async move {
                let info = api.info().await?;
                Ok::<_, ClientError>((api, info))
            });
        }
        let mut last_error = ClientError::Invalid("no control server address given".into());
        while let Some(result) = probes.join_next().await {
            match result {
                Ok(Ok((api, info))) => {
                    if expected.is_some_and(|key| key != info.server_key) {
                        last_error = ClientError::Invalid(format!(
                            "{} answered with another server key",
                            api.base_url()
                        ));
                        continue;
                    }
                    probes.abort_all();
                    return Ok((api, info));
                }
                Ok(Err(error)) => last_error = error,
                Err(error) => last_error = ClientError::transport(error),
            }
        }
        Err(last_error)
    }

    pub fn base_url(&self) -> &str {
        self.routes.base()
    }

    pub fn session_token(&self) -> Option<String> {
        self.session
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Restores a session saved earlier (for example in the keychain).
    pub fn set_session_token(&self, token: Option<String>) {
        *self.session.write().unwrap_or_else(PoisonError::into_inner) = token;
    }

    async fn call<B: Serialize, R: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        body: Option<&B>,
    ) -> Result<R, ClientError> {
        let bytes = self.send(method, path, body).await?;
        serde_json::from_slice(&bytes).map_err(ClientError::transport)
    }

    async fn call_empty<B: Serialize>(
        &self,
        method: Method,
        path: &str,
        body: Option<&B>,
    ) -> Result<(), ClientError> {
        self.send(method, path, body).await.map(drop)
    }

    async fn send<B: Serialize>(
        &self,
        method: Method,
        path: &str,
        body: Option<&B>,
    ) -> Result<Vec<u8>, ClientError> {
        let client = self
            .http
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let probe = |url: String| {
            let client = client.clone();
            async move {
                client
                    .get(format!("{url}/v1/info"))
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
        let mut address = self.routes.select(probe).await.ok_or_else(|| {
            ClientError::Transport("no verified control entry is reachable".into())
        })?;
        // A fresh dial grant does not consume a code or change permissions.
        let repeatable = method == Method::GET
            || (method == Method::POST
                && path.starts_with("/v1/nodes/")
                && path.ends_with("/grants"));
        for remaining in (0..self.routes.attempts()).rev() {
            let mut request = client.request(method.clone(), format!("{address}{path}"));
            if path != "/v1/info"
                && let Some(token) = self.session_token()
            {
                request = request.bearer_auth(token);
            }
            if let Some(body) = body {
                request = request.json(body);
            }
            if repeatable && remaining > 0 {
                request = request.timeout(READ_TIMEOUT);
            }
            let failure = match request.send().await {
                Ok(response) if response.status().is_success() => match response.bytes().await {
                    Ok(bytes) => {
                        self.routes.answered(address);
                        return Ok(bytes.to_vec());
                    }
                    Err(error) if repeatable => ClientError::transport(error),
                    Err(error) => return Err(ClientError::transport(error)),
                },
                Ok(response) if matches!(response.status().as_u16(), 502..=504 | 520..=524) => {
                    if !repeatable || remaining == 0 {
                        self.routes.invalidate();
                        return Err(Self::api_error(response).await);
                    }
                    ClientError::Api {
                        status: response.status().as_u16(),
                        code: String::new(),
                        message: String::new(),
                    }
                }
                Ok(response) => return Err(Self::api_error(response).await),
                // Never replay a write if the server may already have received it.
                Err(error) if error.is_connect() || (repeatable && !error.is_builder()) => {
                    ClientError::transport(error)
                }
                Err(error) => {
                    self.routes.invalidate();
                    return Err(ClientError::transport(error));
                }
            };
            if remaining > 0
                && let Some(next) = self.routes.next(address, probe).await
            {
                address = next;
            } else {
                self.routes.invalidate();
                return Err(failure);
            }
        }
        Err(ClientError::Transport("no control entry".into()))
    }

    async fn api_error(response: reqwest::Response) -> ClientError {
        let status = response.status();
        let body = response.json::<ErrorBody>().await.ok();
        let message = body.as_ref().map(|b| b.message.clone()).unwrap_or_default();
        // Answers the app tells apart, whatever their status.
        match body.as_ref().map(|b| b.error.as_str()) {
            Some("different_network") => return ClientError::DifferentNetwork(message),
            Some("code_used") => return ClientError::CodeUsed(message),
            _ => {}
        }
        match status.as_u16() {
            401 => ClientError::Unauthorized,
            403 => ClientError::Forbidden(message),
            404 => ClientError::NotFound,
            code => ClientError::Api {
                status: code,
                code: body.map(|b| b.error).unwrap_or_default(),
                message,
            },
        }
    }

    pub async fn info(&self) -> Result<ServerInfo, ClientError> {
        self.call::<(), _>(Method::GET, "/v1/info", None).await
    }

    pub async fn login(&self, username: &str, password: &str) -> Result<Session, ClientError> {
        let body = Credentials {
            username: username.to_owned(),
            password: password.to_owned(),
            invite_code: None,
        };
        let session: Session = self
            .call(Method::POST, "/v1/auth/login", Some(&body))
            .await?;
        self.set_session_token(Some(session.token.clone()));
        Ok(session)
    }

    /// Creates an account and signs it in. `invite_code` is a registration
    /// channel's code: required while the server's registration is closed
    /// (see [`ServerInfo::invites`]), optional while it is open, where it
    /// puts the account in that channel. Every unusable code is refused
    /// with the same 403 answer.
    pub async fn sign_up(
        &self,
        username: &str,
        password: &str,
        invite_code: Option<&str>,
    ) -> Result<Session, ClientError> {
        let body = Credentials {
            username: username.to_owned(),
            password: password.to_owned(),
            invite_code: invite_code
                .map(str::trim)
                .filter(|code| !code.is_empty())
                .map(str::to_owned),
        };
        let session: Session = self
            .call(Method::POST, "/v1/auth/register", Some(&body))
            .await?;
        self.set_session_token(Some(session.token.clone()));
        Ok(session)
    }

    /// Signs in with a ticket from an identity provider the server trusts
    /// (for example `primuse-ai`).
    pub async fn exchange(&self, provider: &str, ticket: &str) -> Result<Session, ClientError> {
        let body = TicketExchange {
            provider: provider.to_owned(),
            ticket: ticket.to_owned(),
        };
        let session: Session = self
            .call(Method::POST, "/v1/auth/exchange", Some(&body))
            .await?;
        self.set_session_token(Some(session.token.clone()));
        Ok(session)
    }

    /// Lets an identity at another service sign into this account too.
    pub async fn link_identity(
        &self,
        provider: &str,
        ticket: &str,
    ) -> Result<LinkedIdentity, ClientError> {
        let body = TicketExchange {
            provider: provider.to_owned(),
            ticket: ticket.to_owned(),
        };
        self.call(Method::POST, "/v1/auth/link", Some(&body)).await
    }

    pub async fn identities(&self) -> Result<Vec<LinkedIdentity>, ClientError> {
        self.call::<(), _>(Method::GET, "/v1/me/identities", None)
            .await
    }

    /// Stops an identity at another service from signing into this account.
    /// Refused for the only way into an account without a password.
    pub async fn unlink_identity(&self, provider: &str) -> Result<(), ClientError> {
        let path = format!("/v1/me/identities/{}", check_id(provider)?);
        self.call_empty::<()>(Method::DELETE, &path, None).await
    }

    pub async fn logout(&self) -> Result<(), ClientError> {
        self.call_empty::<()>(Method::POST, "/v1/auth/logout", None)
            .await?;
        self.set_session_token(None);
        Ok(())
    }

    pub async fn me(&self) -> Result<UserView, ClientError> {
        self.call::<(), _>(Method::GET, "/v1/me", None).await
    }

    /// Deletes the signed-in account with everything that belongs to it
    /// (its devices, its nodes and their shares, the shares it holds, its
    /// links to identity providers), then forgets the session as
    /// [`Self::logout`] does. The server's last administrator is refused
    /// with a 409 [`ClientError::Api`]; nothing is deleted then.
    pub async fn delete_account(&self) -> Result<(), ClientError> {
        self.call_empty::<()>(Method::DELETE, "/v1/me", None)
            .await?;
        self.set_session_token(None);
        Ok(())
    }

    /// Registers this app install under the signed-in account, proving that
    /// it holds `identity`.
    pub async fn register_device(
        &self,
        identity: &SecretIdentity,
        name: &str,
        platform: Option<&str>,
    ) -> Result<DeviceView, ClientError> {
        let challenge: Challenge = self
            .call::<(), _>(Method::POST, "/v1/devices/challenge", None)
            .await?;
        let body = RegisterDevice {
            endpoint_id: identity.public(),
            name: name.to_owned(),
            platform: platform.map(str::to_owned),
            signature: sign_proof(identity, ProofPurpose::RegisterDevice, &challenge.challenge),
            challenge: challenge.challenge,
        };
        self.call(Method::POST, "/v1/devices", Some(&body)).await
    }

    pub async fn devices(&self) -> Result<Vec<DeviceView>, ClientError> {
        self.call::<(), _>(Method::GET, "/v1/devices", None).await
    }

    pub async fn remove_device(&self, device_id: &str) -> Result<(), ClientError> {
        let path = format!("/v1/devices/{}", check_id(device_id)?);
        self.call_empty::<()>(Method::DELETE, &path, None).await
    }

    /// Nodes the account owns or that were shared with it.
    pub async fn nodes(&self) -> Result<Vec<NodeView>, ClientError> {
        self.call::<(), _>(Method::GET, "/v1/nodes", None).await
    }

    pub async fn grant(
        &self,
        node_id: &str,
        request: &GrantRequest,
    ) -> Result<GrantReply, ClientError> {
        let path = format!("/v1/nodes/{}/grants", check_id(node_id)?);
        self.call(Method::POST, &path, Some(request)).await
    }

    /// Approves a node that shows `user_code`; it joins this account.
    ///
    /// Takes the full code (16 symbols, from anywhere) or its first 8 (only
    /// on the network the node is on; elsewhere the answer is
    /// [`ClientError::DifferentNetwork`]); case, spaces and dashes do not
    /// matter. A code that already added its node to another account is
    /// [`ClientError::CodeUsed`]; typed again by the same account, it
    /// answers the same node.
    pub async fn approve_node(&self, user_code: &str) -> Result<DeviceView, ClientError> {
        // Other lengths go as typed and the server tells what it makes of them.
        let user_code = EnrollCode::parse(user_code).map_or_else(
            || user_code.trim().to_owned(),
            |code| code.as_str().to_owned(),
        );
        let body = EnrollApprove { user_code };
        self.call(Method::POST, "/v1/enroll/approve", Some(&body))
            .await
    }

    /// A one-time key for enrolling a headless node.
    pub async fn create_enroll_key(&self) -> Result<EnrollKey, ClientError> {
        self.call::<(), _>(Method::POST, "/v1/enroll/keys", None)
            .await
    }

    pub async fn shares(&self, node_id: &str) -> Result<Vec<ShareView>, ClientError> {
        let path = format!("/v1/nodes/{}/shares", check_id(node_id)?);
        self.call::<(), _>(Method::GET, &path, None).await
    }

    pub async fn share(
        &self,
        node_id: &str,
        request: &ShareRequest,
    ) -> Result<ShareView, ClientError> {
        let path = format!("/v1/nodes/{}/shares", check_id(node_id)?);
        self.call(Method::POST, &path, Some(request)).await
    }

    pub async fn unshare(&self, share_id: &str) -> Result<(), ClientError> {
        let path = format!("/v1/shares/{}", check_id(share_id)?);
        self.call_empty::<()>(Method::DELETE, &path, None).await
    }

    pub async fn family(&self, device: Option<&str>) -> Result<Family, ClientError> {
        let path = match device {
            Some(id) => format!("/v1/family?deviceId={}", check_id(id)?),
            None => "/v1/family".to_owned(),
        };
        self.call::<(), _>(Method::GET, &path, None).await
    }

    pub async fn invite(&self, request: &InviteRequest) -> Result<InviteCode, ClientError> {
        self.call(Method::POST, "/v1/family/invites", Some(request))
            .await
    }

    pub async fn claim_invite(&self, request: &ClaimRequest) -> Result<Claim, ClientError> {
        self.call(Method::POST, "/v1/family/claim", Some(request))
            .await
    }

    pub async fn approve_invite(&self, id: &str, approval: &Approval) -> Result<(), ClientError> {
        let path = format!("/v1/family/invites/{}/approve", check_id(id)?);
        self.call_empty(Method::POST, &path, Some(approval)).await
    }

    pub async fn cancel_invite(&self, id: &str) -> Result<(), ClientError> {
        let path = format!("/v1/family/invites/{}", check_id(id)?);
        self.call_empty::<()>(Method::DELETE, &path, None).await
    }

    pub async fn unlink_website(&self) -> Result<(), ClientError> {
        self.call_empty::<()>(Method::DELETE, "/v1/family/web", None)
            .await
    }

    pub async fn admin_settings(&self) -> Result<Settings, ClientError> {
        self.call::<(), _>(Method::GET, "/v1/admin/settings", None)
            .await
    }

    pub async fn admin_update_settings(
        &self,
        patch: &SettingsPatch,
    ) -> Result<Settings, ClientError> {
        self.call(Method::PATCH, "/v1/admin/settings", Some(patch))
            .await
    }

    pub async fn admin_users(&self) -> Result<Vec<AdminUserView>, ClientError> {
        self.call::<(), _>(Method::GET, "/v1/admin/users", None)
            .await
    }

    pub async fn admin_create_user(
        &self,
        request: &AdminCreateUser,
    ) -> Result<AdminUserView, ClientError> {
        self.call(Method::POST, "/v1/admin/users", Some(request))
            .await
    }

    pub async fn admin_update_user(
        &self,
        user_id: &str,
        patch: &AdminUserPatch,
    ) -> Result<AdminUserView, ClientError> {
        let path = format!("/v1/admin/users/{}", check_id(user_id)?);
        self.call(Method::PATCH, &path, Some(patch)).await
    }

    pub async fn admin_channels(&self) -> Result<Vec<ChannelView>, ClientError> {
        self.call::<(), _>(Method::GET, "/v1/admin/channels", None)
            .await
    }

    pub async fn admin_create_channel(
        &self,
        request: &ChannelCreate,
    ) -> Result<ChannelView, ClientError> {
        self.call(Method::POST, "/v1/admin/channels", Some(request))
            .await
    }

    /// `channel` is a channel id or name.
    pub async fn admin_update_channel(
        &self,
        channel: &str,
        patch: &ChannelPatch,
    ) -> Result<ChannelView, ClientError> {
        let path = format!("/v1/admin/channels/{}", check_id(channel)?);
        self.call(Method::PATCH, &path, Some(patch)).await
    }

    pub async fn admin_channel_invites(
        &self,
        channel: &str,
    ) -> Result<Vec<InviteView>, ClientError> {
        let path = format!("/v1/admin/channels/{}/invites", check_id(channel)?);
        self.call::<(), _>(Method::GET, &path, None).await
    }

    /// The reply carries the code; the server keeps only its hash.
    pub async fn admin_create_invite(
        &self,
        channel: &str,
        request: &InviteCreate,
    ) -> Result<InviteCreated, ClientError> {
        let path = format!("/v1/admin/channels/{}/invites", check_id(channel)?);
        self.call(Method::POST, &path, Some(request)).await
    }

    pub async fn admin_revoke_invite(&self, invite_id: &str) -> Result<(), ClientError> {
        let path = format!("/v1/admin/invites/{}", check_id(invite_id)?);
        self.call_empty::<()>(Method::DELETE, &path, None).await
    }

    pub async fn admin_edges(&self) -> Result<Vec<EdgeView>, ClientError> {
        self.call::<(), _>(Method::GET, "/v1/admin/edges", None)
            .await
    }

    pub async fn admin_invite_edge(
        &self,
        request: &EdgeInvite,
    ) -> Result<EdgeInviteReply, ClientError> {
        self.call(Method::POST, "/v1/admin/edges", Some(request))
            .await
    }

    pub async fn admin_update_edge(
        &self,
        edge_id: &str,
        patch: &EdgePatch,
    ) -> Result<EdgeView, ClientError> {
        let path = format!("/v1/admin/edges/{}", check_id(edge_id)?);
        self.call(Method::PATCH, &path, Some(patch)).await
    }
}
