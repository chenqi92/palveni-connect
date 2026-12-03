//! JSON bodies of the control server's HTTP API (`/v1`).
//!
//! Field names are camelCase, like the Palveni Server API, so the Swift
//! clients decode both with the same conventions.

use serde::{Deserialize, Serialize};

use crate::grant::ServiceScope;
use crate::identity::EndpointKey;

pub const API_VERSION_PREFIX: &str = "/v1";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RegistrationMode {
    /// Only an administrator creates accounts (the default).
    Closed,
    /// Anyone who can reach the server can sign up.
    Open,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerInfo {
    pub server_key: EndpointKey,
    pub version: String,
    pub registration: RegistrationMode,
    pub relays: RelayDirectory,
}

/// The two kinds of relay.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RelayTier {
    /// Rate limited; every registered endpoint may use it to set up
    /// connections and punch holes. Not enough bandwidth to stream media.
    Signal,
    /// Full bandwidth; only for accounts with a data-relay allowance, and
    /// only while the operator has it switched on.
    Data,
}

impl RelayTier {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Signal => "signal",
            Self::Data => "data",
        }
    }
}

/// One relay, run by the control server itself or by an edge.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RelayInfo {
    /// The URL endpoints dial, written the way iroh writes relay URLs.
    pub url: String,
    /// Operator label, e.g. `local` or `east-1`.
    pub name: String,
    /// Free-form region hint such as `central`, `east` or `west`. Endpoints
    /// do not rely on it: they measure latency to every relay and home on
    /// the nearest.
    pub region: Option<String>,
}

/// Relays currently available.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RelayDirectory {
    pub signal: Vec<RelayInfo>,
    /// Listed only while the operator has the data relay switched on.
    pub data: Vec<RelayInfo>,
}

impl RelayDirectory {
    pub fn tier(&self, tier: RelayTier) -> &[RelayInfo] {
        match tier {
            RelayTier::Signal => &self.signal,
            RelayTier::Data => &self.data,
        }
    }

    pub fn urls(&self, tier: RelayTier) -> Vec<String> {
        self.tier(tier)
            .iter()
            .map(|relay| relay.url.clone())
            .collect()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Credentials {
    pub username: String,
    pub password: String,
}

/// Signs in with a ticket from a trusted identity provider
/// (`POST /v1/auth/exchange`), or links that identity to the signed-in
/// account (`POST /v1/auth/link`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TicketExchange {
    /// The provider's id in the control server's configuration, e.g. `primuse-ai`.
    pub provider: String,
    pub ticket: String,
}

/// An identity at another service that signs into this account.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkedIdentity {
    pub provider: String,
    pub subject: String,
    pub created_at: u64,
    pub last_seen_at: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UserView {
    pub id: String,
    pub username: String,
    pub is_admin: bool,
    /// Effective data-relay allowance (operator switch and account state).
    pub data_relay: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Session {
    pub token: String,
    pub expires_at: u64,
    pub user: UserView,
}

/// From `POST /v1/devices/challenge` (signed in) or `POST /v1/enroll/challenge`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Challenge {
    pub challenge: String,
    pub expires_at: u64,
}

/// Registers the calling app install (a client device) under the session's user.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RegisterDevice {
    pub endpoint_id: EndpointKey,
    pub name: String,
    pub platform: Option<String>,
    pub challenge: String,
    /// Hex signature from [`crate::proof::sign_proof`] with `RegisterDevice`.
    pub signature: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceKind {
    Client,
    Node,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceView {
    pub id: String,
    pub kind: DeviceKind,
    pub endpoint_id: EndpointKey,
    pub name: String,
    pub platform: Option<String>,
    pub created_at: u64,
    pub last_seen_at: Option<u64>,
}

/// A one-time key that enrolls a headless node (for example a Docker container).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnrollKey {
    pub key: String,
    pub expires_at: u64,
}

/// Starts the code flow: the node shows `userCode`, the owner approves it in an app.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnrollStart {
    pub endpoint_id: EndpointKey,
    pub name: String,
    pub platform: Option<String>,
    pub challenge: String,
    /// Hex signature from [`crate::proof::sign_proof`] with `EnrollNode`.
    pub signature: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnrollStarted {
    pub enroll_id: String,
    pub user_code: String,
    /// Only the node knows this; it must accompany every poll.
    pub poll_secret: String,
    pub expires_at: u64,
    pub interval_secs: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnrollApprove {
    pub user_code: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnrollPoll {
    pub enroll_id: String,
    pub poll_secret: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EnrollStatus {
    Pending,
    Approved,
    Expired,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnrollPollResult {
    pub status: EnrollStatus,
    /// Returned exactly once, on the first poll after approval.
    pub credentials: Option<NodeCredentials>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnrollWithKey {
    pub enroll_key: String,
    pub endpoint_id: EndpointKey,
    pub name: String,
    pub platform: Option<String>,
    pub challenge: String,
    pub signature: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NodeCredentials {
    pub device_id: String,
    /// Bearer token for the `/v1/node/*` endpoints.
    pub token: String,
    pub owner_id: String,
    /// Shown by the node so its operator can confirm whose account it joined.
    pub owner_name: String,
    /// The key that signs grants; the node pins it.
    pub server_key: EndpointKey,
}

/// How to reach an endpoint: its home relay and direct socket addresses.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DialInfo {
    pub relay_url: Option<String>,
    pub direct_addrs: Vec<String>,
}

/// A service a node offers. The target address stays on the node.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServiceInfo {
    pub id: String,
    pub name: String,
    /// Hint for apps: `http`, `https`, `smb`, `webdav`, `subsonic`, `tcp`…
    pub kind: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NodeSync {
    pub addr: DialInfo,
    pub services: Vec<ServiceInfo>,
    /// Last revocation sequence number the node has applied.
    pub revocation_cursor: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Revocation {
    pub client: EndpointKey,
    pub revoked_at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NodeSyncReply {
    /// Relays the node may register with; it homes on the nearest one.
    /// Empty means the node is reachable by direct connections only.
    pub relays: Vec<String>,
    pub revocations: Vec<Revocation>,
    pub revocation_cursor: u64,
    /// More revocations are waiting past `revocation_cursor`: sync again
    /// right away (and, at start-up, before accepting tunnels).
    #[serde(default)]
    pub more: bool,
    pub server_time: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NodeView {
    pub id: String,
    pub name: String,
    pub endpoint_id: EndpointKey,
    pub owner_id: String,
    pub owner_name: String,
    /// True when the node belongs to someone else and was shared with the caller.
    pub shared: bool,
    pub online: bool,
    pub last_seen_at: Option<u64>,
    pub services: Vec<ServiceInfo>,
    /// What the caller may open.
    pub scope: ServiceScope,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GrantRequest {
    /// One of the caller's own client devices.
    pub device_id: String,
    /// Defaults to everything the caller may open.
    pub services: Option<ServiceScope>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NodeDial {
    pub endpoint_id: EndpointKey,
    pub relay_url: Option<String>,
    pub direct_addrs: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GrantReply {
    pub grant: String,
    pub expires_at: u64,
    pub node: NodeDial,
    /// Whether this tunnel may carry data over a relay.
    pub relay: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShareRequest {
    pub username: String,
    pub services: ServiceScope,
    pub expires_at: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShareView {
    pub id: String,
    pub node_id: String,
    pub grantee_id: String,
    pub grantee_name: String,
    pub services: ServiceScope,
    pub created_at: u64,
    pub expires_at: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    pub registration: RegistrationMode,
    /// Operator switch for the full-bandwidth relay. Off by default.
    pub data_relay_enabled: bool,
    /// When on, every account gets the data relay; otherwise only accounts
    /// an administrator allowed. Off by default.
    pub data_relay_open_to_all: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsPatch {
    pub registration: Option<RegistrationMode>,
    pub data_relay_enabled: Option<bool>,
    pub data_relay_open_to_all: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdminUserView {
    pub id: String,
    pub username: String,
    pub is_admin: bool,
    pub disabled: bool,
    pub data_relay_allowed: bool,
    pub created_at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdminCreateUser {
    pub username: String,
    pub password: String,
    #[serde(default)]
    pub is_admin: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdminUserPatch {
    pub disabled: Option<bool>,
    pub is_admin: Option<bool>,
    pub data_relay_allowed: Option<bool>,
}

// ------------------------------------------------------------------ edges

/// An administrator invites an edge relay; the edge joins with the token.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EdgeInvite {
    /// Unique label, e.g. `east-1`.
    pub name: String,
    pub region: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EdgeInviteReply {
    /// One-time `pcj_` token, shown once.
    pub join_token: String,
    pub expires_at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EdgeRelay {
    pub tier: RelayTier,
    pub url: String,
}

/// Sent once by a new edge. Its relay URLs are fixed from then on: an edge
/// that moves joins again with a new invitation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EdgeJoin {
    pub join_token: String,
    pub relays: Vec<EdgeRelay>,
    pub version: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EdgeCredentials {
    pub edge_id: String,
    pub name: String,
    /// Bearer token (`pce_`) for the `/v1/edge/*` endpoints.
    pub token: String,
    pub server_key: EndpointKey,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TierEndpoints {
    pub tier: RelayTier,
    pub endpoints: Vec<EndpointKey>,
}

/// Sent by an edge every few seconds with the endpoints it currently serves.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EdgeHeartbeat {
    pub connected: Vec<TierEndpoints>,
    pub version: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EdgeHeartbeatReply {
    /// False when an administrator disabled the edge: it must drop every
    /// connection and admit nobody until enabled again.
    pub enabled: bool,
    /// Connected endpoints that lost access and must be disconnected.
    pub disconnect: Vec<TierEndpoints>,
    pub server_time: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EdgeAdmit {
    pub tier: RelayTier,
    pub endpoint: EndpointKey,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EdgeAdmitReply {
    pub allow: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EdgeView {
    pub id: String,
    pub name: String,
    pub region: Option<String>,
    pub relays: Vec<EdgeRelay>,
    pub enabled: bool,
    pub online: bool,
    pub created_at: u64,
    pub last_seen_at: Option<u64>,
    pub version: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EdgePatch {
    pub enabled: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ErrorBody {
    /// Stable machine-readable code, e.g. `not_found`.
    pub error: String,
    pub message: String,
}
