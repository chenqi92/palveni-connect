//! Bindings for apps (Swift through UniFFI).
//!
//! The surface is small on purpose: an app keeps one [`ConnectClient`] per
//! account, registers its install once, lists nodes, and asks for a
//! [`ServiceEndpoint`] per source. The endpoint is a stable loopback port
//! (`http://127.0.0.1:<port>`) that the app's existing networking code uses
//! as the source address; tunnels are opened, shared and re-opened behind it.
//!
//! The node lock: [`generate_lock_key`] makes the owner's lock key (keep it in
//! a keychain that syncs between the owner's devices, never on the server),
//! [`sign_device_certificate`] certifies devices, and
//! [`ConnectClient::lock_node`] / [`ConnectClient::change_node_lock`] lock a
//! node through the tunnel.

use std::sync::{Arc, Mutex, PoisonError, RwLock};

use palveni_connect_client::lock::{NodeLock, certify_device, fingerprint};
use palveni_connect_client::{
    ClientError, Connector, ConnectorOptions, ControlApi, PathKind, ServiceEndpoint as Endpoint,
};
use palveni_connect_proto::api::{DeviceView, NodeView, RelayInfo, ServerInfo, ShareRequest};
use palveni_connect_proto::time::unix_now;
use palveni_connect_proto::{EndpointKey, SecretIdentity, ServiceScope};

uniffi::setup_scaffolding!("palveni_connect_ffi");

// ------------------------------------------------------------------ errors

#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum ConnectError {
    /// Not signed in, or the session expired.
    #[error("sign-in required")]
    Unauthorized,
    #[error("not found")]
    NotFound,
    #[error("not allowed: {message}")]
    Forbidden { message: String },
    /// The node refused; `code` is one of the protocol's refusal codes, such
    /// as `direct_path_required`, `service_not_granted` or `not_certified`.
    #[error("the node refused ({code}): {message}")]
    Refused { code: String, message: String },
    #[error("network error: {message}")]
    Network { message: String },
    #[error("timed out: {message}")]
    Timeout { message: String },
    #[error("{message}")]
    Invalid { message: String },
    #[error("server error {status}: {message}")]
    Server { status: u16, message: String },
    /// `serve_on` asked for a loopback port another program holds.
    #[error("port {port} is already in use")]
    PortInUse { port: u16 },
    /// `approve_node` got a node's short code (its first 8 symbols) on
    /// another network than the node's. Ask for the full code the node shows
    /// (16 symbols, accepted from anywhere; case, spaces and dashes do not
    /// matter), or suggest an enrollment key. A wrong or expired code, short
    /// or full, is `NotFound`.
    #[error("{message}")]
    DifferentNetwork { message: String },
    /// `approve_node` got a code that already added its node to another
    /// account. Tell the person that if this was not them, they should reset
    /// the node's identity on the node and enroll it again. Typed again by
    /// the account it added the node to, a used code returns that node.
    #[error("{message}")]
    CodeUsed { message: String },
}

impl From<ClientError> for ConnectError {
    fn from(error: ClientError) -> Self {
        match error {
            ClientError::Unauthorized => Self::Unauthorized,
            ClientError::NotFound => Self::NotFound,
            ClientError::Forbidden(message) => Self::Forbidden { message },
            ClientError::Refused { code, message } => Self::Refused {
                code: serde_name(&code),
                message,
            },
            ClientError::Api {
                status, message, ..
            } => Self::Server { status, message },
            ClientError::Closed(message) | ClientError::Transport(message) => {
                Self::Network { message }
            }
            ClientError::Timeout(message) => Self::Timeout {
                message: message.to_owned(),
            },
            ClientError::Invalid(message) => Self::Invalid { message },
            ClientError::PortInUse(port) => Self::PortInUse { port },
            ClientError::DifferentNetwork(message) => Self::DifferentNetwork { message },
            ClientError::CodeUsed(message) => Self::CodeUsed { message },
        }
    }
}

fn serde_name(code: &palveni_connect_proto::wire::RefusalCode) -> String {
    format!("{code:?}")
        .chars()
        .enumerate()
        .fold(String::new(), |mut name, (index, c)| {
            if c.is_uppercase() && index > 0 {
                name.push('_');
            }
            name.extend(c.to_lowercase());
            name
        })
}

fn invalid(message: impl Into<String>) -> ConnectError {
    ConnectError::Invalid {
        message: message.into(),
    }
}

// ----------------------------------------------------------------- records

#[derive(Debug, Clone, uniffi::Record)]
pub struct ConnectRelay {
    pub url: String,
    pub name: String,
    pub region: Option<String>,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct ConnectServerInfo {
    pub server_key: String,
    pub version: String,
    pub registration_open: bool,
    pub signal_relays: Vec<ConnectRelay>,
    /// Empty while the operator has the data relay switched off.
    pub data_relays: Vec<ConnectRelay>,
    /// Some registration channel takes sign-ups with an invite code: offer
    /// a field for one in the sign-up form (required while
    /// `registration_open` is false). False with older servers.
    pub invites: bool,
}

/// An identity at another service that signs into this account; the
/// person's id at that service stays on the server.
#[derive(Debug, Clone, uniffi::Record)]
pub struct ConnectLinkedIdentity {
    pub provider: String,
    pub created_at: u64,
    pub last_seen_at: Option<u64>,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct ConnectUser {
    pub id: String,
    pub username: String,
    pub is_admin: bool,
    /// Whether this account currently has a data-relay allowance.
    pub data_relay: bool,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct ConnectSession {
    /// Keep it in the keychain and pass it back with `set_session`.
    pub token: String,
    pub expires_at: u64,
    pub user: ConnectUser,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct ConnectDevice {
    pub id: String,
    /// `client` (an app install) or `node` (a home node).
    pub kind: String,
    pub endpoint_id: String,
    pub name: String,
    pub platform: Option<String>,
    pub created_at: u64,
    pub last_seen_at: Option<u64>,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct ConnectService {
    pub id: String,
    pub name: String,
    /// Hint: `http`, `https`, `smb`, `webdav`, `subsonic`, `tcp`…
    pub kind: String,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct ConnectNode {
    pub id: String,
    pub name: String,
    pub endpoint_id: String,
    pub owner_name: String,
    /// True when someone else's node was shared with this account.
    pub shared: bool,
    pub online: bool,
    pub last_seen_at: Option<u64>,
    pub services: Vec<ConnectService>,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct ConnectEnrollKey {
    pub key: String,
    pub expires_at: u64,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct ConnectShare {
    pub id: String,
    pub node_id: String,
    pub grantee_name: String,
    pub services: Vec<String>,
    pub expires_at: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ConnectPathKind {
    Direct,
    Relay,
    Unknown,
}

/// An owner's lock key. `secret` stays on the owner's devices (for example
/// in a keychain item that syncs between them) and never goes to the
/// control server.
#[derive(Debug, Clone, uniffi::Record)]
pub struct ConnectLockKey {
    pub secret: Vec<u8>,
    /// 64 hex characters: what a node trusts, and what goes into
    /// `PALVENI_NODE_LOCK_KEYS` in a setup command.
    pub public_key: String,
    /// `7aa9-5f00-ab30-7937`, for showing to people.
    pub fingerprint: String,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct ConnectLockKeyInfo {
    pub public_key: String,
    pub fingerprint: String,
}

/// A node's lock, as the node itself reports it.
#[derive(Debug, Clone, uniffi::Record)]
pub struct ConnectNodeLock {
    pub locked: bool,
    pub keys: Vec<ConnectLockKeyInfo>,
    /// Goes up with every change.
    pub generation: u64,
    /// While unlocked and still taking its first lock from the owner's
    /// device (30 minutes after enrolling with a code): until when.
    pub first_lock_until: Option<u64>,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct ConnectPath {
    pub kind: ConnectPathKind,
    pub rtt_ms: Option<u64>,
    /// `ip:1.2.3.4:5678` or `relay:https://…`.
    pub remote: Option<String>,
}

fn key_info(key: &EndpointKey) -> ConnectLockKeyInfo {
    ConnectLockKeyInfo {
        public_key: key.to_string(),
        fingerprint: fingerprint(key),
    }
}

fn node_lock(lock: &NodeLock) -> ConnectNodeLock {
    ConnectNodeLock {
        locked: lock.is_locked(),
        keys: lock.keys.iter().map(key_info).collect(),
        generation: lock.generation,
        first_lock_until: lock.first_lock_until,
    }
}

fn public_key(text: &str) -> Result<EndpointKey, ConnectError> {
    text.trim()
        .parse()
        .map_err(|_| invalid(format!("`{text}` is not a public key (64 hex characters)")))
}

fn public_keys(texts: &[String]) -> Result<Vec<EndpointKey>, ConnectError> {
    texts.iter().map(|text| public_key(text)).collect()
}

fn relay(info: &RelayInfo) -> ConnectRelay {
    ConnectRelay {
        url: info.url.clone(),
        name: info.name.clone(),
        region: info.region.clone(),
    }
}

fn server_info(info: &ServerInfo) -> ConnectServerInfo {
    ConnectServerInfo {
        server_key: info.server_key.to_string(),
        version: info.version.clone(),
        registration_open: info.registration == palveni_connect_proto::api::RegistrationMode::Open,
        signal_relays: info.relays.signal.iter().map(relay).collect(),
        data_relays: info.relays.data.iter().map(relay).collect(),
        invites: info.invites,
    }
}

fn device(view: DeviceView) -> ConnectDevice {
    ConnectDevice {
        id: view.id,
        kind: match view.kind {
            palveni_connect_proto::api::DeviceKind::Client => "client".to_owned(),
            palveni_connect_proto::api::DeviceKind::Node => "node".to_owned(),
        },
        endpoint_id: view.endpoint_id.to_string(),
        name: view.name,
        platform: view.platform,
        created_at: view.created_at,
        last_seen_at: view.last_seen_at,
    }
}

fn node(view: NodeView) -> ConnectNode {
    ConnectNode {
        id: view.id,
        name: view.name,
        endpoint_id: view.endpoint_id.to_string(),
        owner_name: view.owner_name,
        shared: view.shared,
        online: view.online,
        last_seen_at: view.last_seen_at,
        services: view
            .services
            .into_iter()
            .map(|service| ConnectService {
                id: service.id,
                name: service.name,
                kind: service.kind,
            })
            .collect(),
    }
}

// ------------------------------------------------------------ device keys

/// A new device secret (32 bytes). Store it in the keychain; it is the
/// install's identity on every node.
#[uniffi::export]
pub fn generate_device_secret() -> Result<Vec<u8>, ConnectError> {
    SecretIdentity::generate()
        .map(|identity| identity.secret_bytes().to_vec())
        .map_err(|error| invalid(error.to_string()))
}

/// The public key (64 hex characters) of a device secret, for display and
/// for owners who certify devices for a locked node.
#[uniffi::export]
pub fn device_public_key(secret: Vec<u8>) -> Result<String, ConnectError> {
    Ok(identity(&secret)?.public().to_string())
}

fn identity(secret: &[u8]) -> Result<SecretIdentity, ConnectError> {
    let bytes: [u8; 32] = secret
        .try_into()
        .map_err(|_| invalid("a device secret is 32 bytes"))?;
    Ok(SecretIdentity::from_secret_bytes(&bytes))
}

// --------------------------------------------------------------- node lock

fn lock_key(identity: &SecretIdentity) -> ConnectLockKey {
    let public = identity.public();
    ConnectLockKey {
        secret: identity.secret_bytes().to_vec(),
        public_key: public.to_string(),
        fingerprint: fingerprint(&public),
    }
}

/// A new lock key for the owner. Store `secret` in a keychain that syncs
/// between the owner's devices; it must never be sent to the server.
#[uniffi::export]
pub fn generate_lock_key() -> Result<ConnectLockKey, ConnectError> {
    SecretIdentity::generate()
        .map(|identity| lock_key(&identity))
        .map_err(|error| invalid(error.to_string()))
}

/// The lock key belonging to a stored secret (32 bytes).
#[uniffi::export]
pub fn lock_key_from_secret(secret: Vec<u8>) -> Result<ConnectLockKey, ConnectError> {
    let identity = identity(&secret).map_err(|_| invalid("a lock key secret is 32 bytes"))?;
    Ok(lock_key(&identity))
}

/// `7aa9-5f00-ab30-7937` for a public key (64 hex characters).
#[uniffi::export]
pub fn lock_key_fingerprint(public_key: String) -> Result<String, ConnectError> {
    Ok(fingerprint(&self::public_key(&public_key)?))
}

/// Certifies a device for the owner's locked nodes: one of the owner's own
/// devices, or the device of someone a node is shared with (their
/// `device_public_key`). `services` empty means every service; `nodes`
/// (node endpoint ids) empty means every node trusting the lock key;
/// `expires_at` in Unix seconds, `None` for no expiry. The device presents
/// the result with `set_certificates`.
#[uniffi::export]
pub fn sign_device_certificate(
    lock_secret: Vec<u8>,
    device_public_key: String,
    label: String,
    services: Vec<String>,
    nodes: Vec<String>,
    expires_at: Option<u64>,
) -> Result<String, ConnectError> {
    let lock = identity(&lock_secret).map_err(|_| invalid("a lock key secret is 32 bytes"))?;
    let services = if services.is_empty() {
        ServiceScope::all()
    } else {
        ServiceScope::only(services)
    };
    Ok(certify_device(
        &lock,
        public_key(&device_public_key)?,
        &label,
        services,
        public_keys(&nodes)?,
        unix_now(),
        expires_at,
    )?)
}

// ----------------------------------------------------------------- client

/// One account on one control server, from one app install.
#[derive(uniffi::Object)]
pub struct ConnectClient {
    api: ControlApi,
    identity: SecretIdentity,
    device_id: Mutex<Option<String>>,
    /// Shared with the connector, so changes reach tunnels opened later.
    certificates: Arc<RwLock<Vec<String>>>,
    dns_servers: Arc<RwLock<Vec<std::net::IpAddr>>>,
    connector: tokio::sync::Mutex<Option<Connector>>,
}

impl ConnectClient {
    fn device_id(&self) -> Option<String> {
        self.device_id
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    async fn connector(&self) -> Result<Connector, ConnectError> {
        let mut guard = self.connector.lock().await;
        if let Some(connector) = guard.as_ref() {
            return Ok(connector.clone());
        }
        let device_id = self
            .device_id()
            .ok_or_else(|| invalid("register this device first (register_device)"))?;
        let info = self.api.info().await?;
        let dns_servers = self
            .dns_servers
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let connector = Connector::bind(
            &self.identity,
            self.api.clone(),
            &device_id,
            &info.relays,
            ConnectorOptions {
                dns_servers,
                ..ConnectorOptions::default()
            },
        )
        .await?
        .with_shared_certificates(self.certificates.clone());
        *guard = Some(connector.clone());
        Ok(connector)
    }
}

#[uniffi::export(async_runtime = "tokio")]
impl ConnectClient {
    /// `control_url` must be `https://` (plain `http://` only to loopback).
    /// `device_secret` comes from `generate_device_secret`, kept in the keychain.
    #[uniffi::constructor]
    pub fn new(control_url: String, device_secret: Vec<u8>) -> Result<Arc<Self>, ConnectError> {
        Ok(Arc::new(Self {
            api: ControlApi::new(&control_url)?,
            identity: identity(&device_secret)?,
            device_id: Mutex::new(None),
            certificates: Arc::new(RwLock::new(Vec::new())),
            dns_servers: Arc::new(RwLock::new(Vec::new())),
            connector: tokio::sync::Mutex::new(None),
        }))
    }

    /// Like `new`, with other addresses of the same control server to use
    /// when `control_url` cannot be reached (for example an entry reachable
    /// from a network where the main address is not). Requests move to the
    /// next address only when no connection could be made.
    #[uniffi::constructor]
    pub fn with_alternates(
        control_url: String,
        alternate_urls: Vec<String>,
        device_secret: Vec<u8>,
    ) -> Result<Arc<Self>, ConnectError> {
        Ok(Arc::new(Self {
            api: ControlApi::with_alternates(&control_url, &alternate_urls)?,
            identity: identity(&device_secret)?,
            device_id: Mutex::new(None),
            certificates: Arc::new(RwLock::new(Vec::new())),
            dns_servers: Arc::new(RwLock::new(Vec::new())),
            connector: tokio::sync::Mutex::new(None),
        }))
    }

    /// The control server address requests go to right now.
    pub fn current_control_url(&self) -> String {
        self.api.current_url().to_owned()
    }

    pub fn device_public_key(&self) -> String {
        self.identity.public().to_string()
    }

    /// Restores a session saved in the keychain (or clears it).
    pub fn set_session(&self, token: Option<String>) {
        self.api.set_session_token(token);
    }

    pub fn session_token(&self) -> Option<String> {
        self.api.session_token()
    }

    /// Restores the device id saved after `register_device`.
    pub fn set_device_id(&self, device_id: Option<String>) {
        *self
            .device_id
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = device_id;
    }

    /// Owner-signed device certificates, for nodes with the node lock on.
    /// They are presented with every tunnel opened from now on (open ones
    /// keep what they presented; `close_tunnels` starts over).
    pub fn set_certificates(&self, certificates: Vec<String>) {
        *self
            .certificates
            .write()
            .unwrap_or_else(PoisonError::into_inner) = certificates;
    }

    /// System DNS server IP addresses (supplied from `ConnectivityManager` on
    /// Android so relay hostnames resolve through the active network's DNS).
    pub fn set_dns_servers(&self, dns_servers: Vec<String>) {
        let parsed: Vec<std::net::IpAddr> = dns_servers
            .iter()
            .filter_map(|raw| raw.trim().parse::<std::net::IpAddr>().ok())
            .filter(|ip| !ip.is_unspecified() && !ip.is_multicast())
            .collect();
        *self
            .dns_servers
            .write()
            .unwrap_or_else(PoisonError::into_inner) = parsed.clone();
        if let Ok(guard) = self.connector.try_lock()
            && let Some(connector) = guard.as_ref()
        {
            connector.set_dns_servers(parsed);
        }
    }

    pub async fn server_info(&self) -> Result<ConnectServerInfo, ConnectError> {
        Ok(server_info(&self.api.info().await?))
    }

    pub async fn login(
        &self,
        username: String,
        password: String,
    ) -> Result<ConnectSession, ConnectError> {
        let session = self.api.login(&username, &password).await?;
        Ok(ConnectSession {
            token: session.token,
            expires_at: session.expires_at,
            user: ConnectUser {
                id: session.user.id,
                username: session.user.username,
                is_admin: session.user.is_admin,
                data_relay: session.user.data_relay,
            },
        })
    }

    /// Creates an account and signs it in. `invite_code` is a registration
    /// channel's code (`XXXX-XXXX-XXXX`; case, spaces and hyphens do not
    /// matter): required while registration is closed, optional while it is
    /// open. Every unusable code is refused with the same `Forbidden` error.
    #[uniffi::method(default(invite_code = None))]
    pub async fn sign_up(
        &self,
        username: String,
        password: String,
        invite_code: Option<String>,
    ) -> Result<ConnectSession, ConnectError> {
        let session = self
            .api
            .sign_up(&username, &password, invite_code.as_deref())
            .await?;
        Ok(ConnectSession {
            token: session.token,
            expires_at: session.expires_at,
            user: ConnectUser {
                id: session.user.id,
                username: session.user.username,
                is_admin: session.user.is_admin,
                data_relay: session.user.data_relay,
            },
        })
    }

    /// Signs in with a ticket from an identity provider the server trusts,
    /// e.g. `exchange("primuse-ai", ticket)`; the account is created on first
    /// use when the server allows it.
    pub async fn exchange(
        &self,
        provider: String,
        ticket: String,
    ) -> Result<ConnectSession, ConnectError> {
        let session = self.api.exchange(&provider, &ticket).await?;
        Ok(ConnectSession {
            token: session.token,
            expires_at: session.expires_at,
            user: ConnectUser {
                id: session.user.id,
                username: session.user.username,
                is_admin: session.user.is_admin,
                data_relay: session.user.data_relay,
            },
        })
    }

    /// Lets an identity at another service sign into this account too. A
    /// `Server` error with status 409 means that identity already signs into
    /// another account.
    pub async fn link_identity(
        &self,
        provider: String,
        ticket: String,
    ) -> Result<(), ConnectError> {
        self.api.link_identity(&provider, &ticket).await?;
        Ok(())
    }

    /// The identities at other services that sign into this account.
    pub async fn identities(&self) -> Result<Vec<ConnectLinkedIdentity>, ConnectError> {
        Ok(self
            .api
            .identities()
            .await?
            .into_iter()
            .map(|identity| ConnectLinkedIdentity {
                provider: identity.provider,
                created_at: identity.created_at,
                last_seen_at: identity.last_seen_at,
            })
            .collect())
    }

    /// Stops an identity at another service from signing into this account.
    /// Refused (a `Server` error with status 400) when it is the only way into
    /// an account without a password.
    pub async fn unlink_identity(&self, provider: String) -> Result<(), ConnectError> {
        self.api.unlink_identity(&provider).await?;
        Ok(())
    }

    /// Signs out and closes every tunnel of this client.
    pub async fn logout(&self) -> Result<(), ConnectError> {
        if let Some(connector) = self.connector.lock().await.take() {
            connector.close().await;
        }
        self.api.logout().await?;
        Ok(())
    }

    /// Deletes the signed-in account on the server with everything that
    /// belongs to it: its devices (this install included), its nodes and
    /// their shares, the shares it holds, and its links to other services
    /// (signing in through one of them later starts a new, empty account).
    /// Then closes every tunnel of this client and forgets the session and
    /// the device id, as signing out does; the device secret and
    /// certificates stay. A `Server` error with status 409 means this is the
    /// server's last administrator; nothing is deleted then.
    pub async fn delete_account(&self) -> Result<(), ConnectError> {
        self.api.delete_account().await?;
        if let Some(connector) = self.connector.lock().await.take() {
            connector.close().await;
        }
        self.set_device_id(None);
        Ok(())
    }

    pub async fn me(&self) -> Result<ConnectUser, ConnectError> {
        let user = self.api.me().await?;
        Ok(ConnectUser {
            id: user.id,
            username: user.username,
            is_admin: user.is_admin,
            data_relay: user.data_relay,
        })
    }

    /// Registers this install under the signed-in account (proving it holds
    /// the device secret) and remembers its id. Safe to call again.
    pub async fn register_device(
        &self,
        name: String,
        platform: Option<String>,
    ) -> Result<ConnectDevice, ConnectError> {
        let view = self
            .api
            .register_device(&self.identity, &name, platform.as_deref())
            .await?;
        self.set_device_id(Some(view.id.clone()));
        Ok(device(view))
    }

    pub async fn devices(&self) -> Result<Vec<ConnectDevice>, ConnectError> {
        Ok(self.api.devices().await?.into_iter().map(device).collect())
    }

    pub async fn remove_device(&self, device_id: String) -> Result<(), ConnectError> {
        Ok(self.api.remove_device(&device_id).await?)
    }

    /// Nodes this account owns or that were shared with it.
    pub async fn nodes(&self) -> Result<Vec<ConnectNode>, ConnectError> {
        Ok(self.api.nodes().await?.into_iter().map(node).collect())
    }

    /// Adds the node showing `code` to this account.
    // The full code (16 symbols) works from anywhere, its first 8 only on
    // the node's network (`DifferentNetwork` elsewhere); see the error cases.
    // (A doc comment would change this function's checksum in the bindings,
    // and with it their compatibility with already built libraries.)
    pub async fn approve_node(&self, code: String) -> Result<ConnectDevice, ConnectError> {
        Ok(device(self.api.approve_node(&code).await?))
    }

    /// A one-time key for enrolling a headless node (for example a container).
    pub async fn create_enroll_key(&self) -> Result<ConnectEnrollKey, ConnectError> {
        let key = self.api.create_enroll_key().await?;
        Ok(ConnectEnrollKey {
            key: key.key,
            expires_at: key.expires_at,
        })
    }

    pub async fn shares(&self, node_id: String) -> Result<Vec<ConnectShare>, ConnectError> {
        Ok(self
            .api
            .shares(&node_id)
            .await?
            .into_iter()
            .map(|share| ConnectShare {
                id: share.id,
                node_id: share.node_id,
                grantee_name: share.grantee_name,
                services: share.services.ids().to_vec(),
                expires_at: share.expires_at,
            })
            .collect())
    }

    /// Shares a node; an empty `services` list shares every service.
    pub async fn share(
        &self,
        node_id: String,
        username: String,
        services: Vec<String>,
        expires_at: Option<u64>,
    ) -> Result<ConnectShare, ConnectError> {
        let request = ShareRequest {
            username,
            services: if services.is_empty() {
                ServiceScope::all()
            } else {
                ServiceScope::only(services)
            },
            expires_at,
        };
        let share = self.api.share(&node_id, &request).await?;
        Ok(ConnectShare {
            id: share.id,
            node_id: share.node_id,
            grantee_name: share.grantee_name,
            services: share.services.ids().to_vec(),
            expires_at: share.expires_at,
        })
    }

    pub async fn unshare(&self, share_id: String) -> Result<(), ConnectError> {
        Ok(self.api.unshare(&share_id).await?)
    }

    /// A stable loopback endpoint for one service of a node. Use
    /// `base_url` as the source's address while the endpoint lives.
    pub async fn serve(
        &self,
        node_id: String,
        service: String,
    ) -> Result<Arc<ServiceEndpoint>, ConnectError> {
        self.serve_on(node_id, service, 0).await
    }

    /// Like `serve`, on a chosen loopback port (0 picks a free one). Apps
    /// that store absolute URLs keep one port per service across launches;
    /// a port already in use is an error rather than a different port.
    pub async fn serve_on(
        &self,
        node_id: String,
        service: String,
        port: u16,
    ) -> Result<Arc<ServiceEndpoint>, ConnectError> {
        let connector = self.connector().await?;
        let endpoint = connector
            .serve(
                &node_id,
                &service,
                std::net::SocketAddr::from(([127, 0, 0, 1], port)),
            )
            .await?;
        Ok(Arc::new(ServiceEndpoint { inner: endpoint }))
    }

    /// A node's lock, read through a tunnel to the node.
    pub async fn node_lock(&self, node_id: String) -> Result<ConnectNodeLock, ConnectError> {
        let lock = self.connector().await?.node_lock(&node_id).await?;
        Ok(node_lock(&lock))
    }

    /// Locks a node that has no lock yet, through the tunnel: only the
    /// node's owner can, within 30 minutes of the node enrolling with the
    /// code it showed. Certify this device with one of the keys and pass the
    /// certificate to `set_certificates` first: once locked, the node closes
    /// tunnels of devices it no longer admits. A node set up with
    /// `PALVENI_NODE_LOCK_KEYS` is locked from its first start instead.
    pub async fn lock_node(
        &self,
        node_id: String,
        public_keys: Vec<String>,
    ) -> Result<ConnectNodeLock, ConnectError> {
        let keys = self::public_keys(&public_keys)?;
        let lock = self.connector().await?.lock_node(&node_id, keys).await?;
        Ok(node_lock(&lock))
    }

    /// Changes a locked node's keys to `public_keys` (rotate, add or remove
    /// keys), signed with `lock_secret`, one of the node's current lock keys.
    /// Unlocking takes local access to the node (`palveni-node lock reset`).
    pub async fn change_node_lock(
        &self,
        node_id: String,
        lock_secret: Vec<u8>,
        public_keys: Vec<String>,
    ) -> Result<ConnectNodeLock, ConnectError> {
        let lock_key =
            identity(&lock_secret).map_err(|_| invalid("a lock key secret is 32 bytes"))?;
        let keys = self::public_keys(&public_keys)?;
        let lock = self
            .connector()
            .await?
            .change_node_lock(&node_id, &lock_key, keys)
            .await?;
        Ok(node_lock(&lock))
    }

    /// Closes every tunnel and the network endpoint (for example when the
    /// app goes to the background for good); service endpoints reopen both
    /// on their next connection. Idle tunnels and an unused endpoint also
    /// close on their own while the app runs.
    pub async fn close_tunnels(&self) {
        if let Some(connector) = self.connector.lock().await.as_ref() {
            connector.close_tunnels().await;
        }
    }

    /// Call when the network changed or the app returns to the foreground,
    /// so paths are re-checked at once.
    pub async fn network_changed(&self) {
        if let Some(connector) = self.connector.lock().await.as_ref() {
            connector.network_changed().await;
        } else {
            self.api.reset_connections();
        }
    }
}

// --------------------------------------------------------------- endpoint

#[derive(uniffi::Object)]
pub struct ServiceEndpoint {
    inner: Endpoint,
}

#[uniffi::export(async_runtime = "tokio")]
impl ServiceEndpoint {
    pub fn port(&self) -> u16 {
        self.inner.local_addr().port()
    }

    /// `"<scheme>://127.0.0.1:<port>"`, e.g. scheme `http`.
    pub fn base_url(&self, scheme: String) -> String {
        format!("{scheme}://{}", self.inner.local_addr())
    }

    pub fn node_id(&self) -> String {
        self.inner.node_id().to_owned()
    }

    pub fn service(&self) -> String {
        self.inner.service().to_owned()
    }

    /// Connects now and checks the service answers.
    pub async fn warm_up(&self) -> Result<(), ConnectError> {
        Ok(self.inner.warm_up().await?)
    }

    pub async fn path(&self) -> Option<ConnectPath> {
        self.inner.path().await.map(|path| ConnectPath {
            kind: match path.kind {
                PathKind::Direct => ConnectPathKind::Direct,
                PathKind::Relay => ConnectPathKind::Relay,
                PathKind::Unknown => ConnectPathKind::Unknown,
            },
            rtt_ms: path
                .rtt
                .map(|rtt| u64::try_from(rtt.as_millis()).unwrap_or(u64::MAX)),
            remote: path.remote,
        })
    }

    /// Whether the open tunnel may carry data over a relay (`None` when no
    /// tunnel is open).
    pub async fn relay_allowed(&self) -> Option<bool> {
        self.inner.relay_allowed().await
    }

    pub fn last_error(&self) -> Option<String> {
        self.inner.last_error()
    }

    pub fn stop(&self) {
        self.inner.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refusal_codes_use_the_wire_names() {
        use palveni_connect_proto::wire::RefusalCode;
        assert_eq!(
            serde_name(&RefusalCode::DirectPathRequired),
            "direct_path_required"
        );
        assert_eq!(serde_name(&RefusalCode::NotCertified), "not_certified");
    }

    #[test]
    fn lock_keys_and_certificates() {
        let lock = generate_lock_key().unwrap();
        assert_eq!(lock.secret.len(), 32);
        let again = lock_key_from_secret(lock.secret.clone()).unwrap();
        assert_eq!(again.public_key, lock.public_key);
        assert_eq!(
            lock_key_fingerprint(lock.public_key.clone()).unwrap(),
            lock.fingerprint
        );
        let device = device_public_key(generate_device_secret().unwrap()).unwrap();
        let certificate = sign_device_certificate(
            lock.secret.clone(),
            device.clone(),
            "phone".into(),
            Vec::new(),
            Vec::new(),
            None,
        )
        .unwrap();
        let trusted: EndpointKey = lock.public_key.parse().unwrap();
        let verified =
            palveni_connect_proto::cert::verify_certificate(&certificate, &[trusted]).unwrap();
        assert_eq!(verified.device.to_string(), device);
        assert!(verified.services.is_all());
        assert!(
            sign_device_certificate(
                lock.secret,
                "zz".into(),
                String::new(),
                vec![],
                vec![],
                None
            )
            .is_err()
        );
        assert_eq!(
            serde_name(&palveni_connect_proto::wire::RefusalCode::FirstLockClosed),
            "first_lock_closed"
        );
    }

    #[test]
    fn enrollment_answers_stay_apart() {
        assert!(matches!(
            ConnectError::from(ClientError::DifferentNetwork("short".into())),
            ConnectError::DifferentNetwork { message } if message == "short"
        ));
        assert!(matches!(
            ConnectError::from(ClientError::CodeUsed("used".into())),
            ConnectError::CodeUsed { message } if message == "used"
        ));
        assert!(matches!(
            ConnectError::from(ClientError::NotFound),
            ConnectError::NotFound
        ));
    }

    #[test]
    fn device_secrets_round_trip() {
        let secret = generate_device_secret().unwrap();
        assert_eq!(secret.len(), 32);
        assert_eq!(device_public_key(secret.clone()).unwrap().len(), 64);
        assert!(device_public_key(vec![1, 2, 3]).is_err());
        assert!(ConnectClient::new("http://connect.example.com".into(), secret).is_err());
    }
}
