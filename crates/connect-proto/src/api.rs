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
    /// Only administrators create accounts, and people with a registration
    /// channel's invite code sign up (the default).
    Closed,
    /// Anyone who can reach the server can sign up; an invite code is
    /// optional and picks the channel.
    Open,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerInfo {
    pub server_key: EndpointKey,
    pub version: String,
    pub registration: RegistrationMode,
    pub relays: RelayDirectory,
    /// Some channel accepts sign-ups with an invite code: apps offer a field
    /// for one (required while registration is closed). Older servers leave
    /// it out.
    #[serde(default)]
    pub invites: bool,
}

/// The two kinds of relay.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RelayTier {
    /// Rate limited; every registered endpoint may use it to set up
    /// connections and punch holes. Not enough bandwidth to stream media.
    Signal,
    /// Full bandwidth; only for accounts with a data-relay allowance (their
    /// own or their registration channel's), and only while the operator
    /// has it switched on.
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
    /// Only for sign-up (`POST /v1/auth/register`): a channel's invite code.
    /// Required while registration is closed; puts the account in that
    /// channel. Older servers ignore it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub invite_code: Option<String>,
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
    /// The code to show, `XXXX-XXXX-XXXX-XXXX` (older servers: `XXXX-XXXX`).
    /// Its first 8 symbols are accepted only from the node's network; see
    /// [`crate::enroll_code`].
    pub user_code: String,
    /// Only the node knows this; it must accompany every poll.
    pub poll_secret: String,
    pub expires_at: u64,
    pub interval_secs: u64,
}

/// Approves a node's code: the full code, or its first 8 symbols from the
/// node's network. A short code from elsewhere is refused with 403
/// `different_network`; a code that already added its node to another
/// account with 409 `code_used`.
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

/// Where a node can be dialed: its home relay.
///
/// Endpoints find direct paths to each other through iroh's own address
/// exchange inside the end-to-end encrypted connection, so the control
/// server needs no network addresses. Current nodes send `direct_addrs`
/// empty (still present, for older servers that require the field); the
/// server ignores whatever older nodes put there and never stores it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DialInfo {
    pub relay_url: Option<String>,
    /// A second, connected signal relay, if supported at both ends.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backup_relay_url: Option<String>,
    #[serde(default)]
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
    /// Omitted by older nodes. An empty report advertises support before
    /// the server requests metering.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay_usage: Option<RelayUsage>,
    /// Some([]) means the node is unlocked. Legacy nodes omit this field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lock_keys: Option<Vec<EndpointKey>>,
}

/// Cumulative across tunnels and relays for this node, so a lost sync
/// response never causes the same bytes to be charged again.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RelayUsage {
    pub meter: u64,
    pub bytes: u64,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RelayQuota {
    /// Zero disables counting. A changed meter starts a new counter.
    pub meter: u64,
    /// Keep serving direct paths even when relay credit has run out.
    pub blocked: bool,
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
    /// Older servers cannot advertise a second home to callers.
    #[serde(default)]
    pub allow_backup_relay: bool,
    #[serde(default)]
    pub relay_quota: RelayQuota,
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

/// What an app needs to dial a node: its key and its home relay.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NodeDial {
    pub endpoint_id: EndpointKey,
    pub relay_url: Option<String>,
    /// A second, connected signal relay, if supported at both ends.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backup_relay_url: Option<String>,
    /// Always empty from current servers, which keep no node addresses;
    /// still sent because older apps require the field.
    #[serde(default)]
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
    /// When on, every account set to [`DataRelayMode::Inherit`] gets the
    /// data relay; otherwise only accounts allowed on their own or by their
    /// registration channel. Accounts set to `off` never do. Off by default.
    pub data_relay_open_to_all: bool,
    /// While the configuration allows the web console, it is open until
    /// this time (Unix seconds); `None` means closed. Opened and closed only
    /// on the server itself (terminal console or command line), never
    /// through the API. Older servers leave it out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub web_console_until: Option<u64>,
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
    /// The account has a data-relay allowance of its own (`on`) or through
    /// its channel (`inherit` in a channel that grants it). The operator
    /// switch and "open to every account" are not counted here.
    pub data_relay_allowed: bool,
    pub created_at: u64,
    /// Older servers leave the fields below out.
    #[serde(default)]
    pub data_relay_mode: DataRelayMode,
    #[serde(default)]
    pub channel_id: Option<String>,
    /// The channel's name.
    #[serde(default)]
    pub channel: Option<String>,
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
    /// Kept for older clients: `true` is [`DataRelayMode::On`], `false` is
    /// [`DataRelayMode::Inherit`]. `data_relay_mode` wins when both are set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data_relay_allowed: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data_relay_mode: Option<DataRelayMode>,
    /// A channel id or name; `null` takes the account out of its channel.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "double_option"
    )]
    pub channel: Option<Option<String>>,
}

/// How an account's data-relay access is decided (when the operator has the
/// data relay switched on).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DataRelayMode {
    /// As its channel says, or as "open to every account" says.
    #[default]
    Inherit,
    /// Allowed, whatever the channel says.
    On,
    /// Never, whatever the channel or "open to every account" say.
    Off,
}

impl DataRelayMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Inherit => "inherit",
            Self::On => "on",
            Self::Off => "off",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "inherit" => Some(Self::Inherit),
            "on" => Some(Self::On),
            "off" => Some(Self::Off),
            _ => None,
        }
    }
}

/// Lets a patch tell "leave it" (field absent) from "clear it" (`null`).
fn double_option<'de, D, T>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer).map(Some)
}

// --------------------------------------------------------------- channels

/// A registration channel: people sign up with one of its invite codes and
/// their accounts follow its data-relay policy unless overridden per account.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelView {
    pub id: String,
    /// Short lowercase slug, e.g. `early-access`.
    pub name: String,
    pub note: Option<String>,
    /// Accounts set to `inherit` may use the data relay.
    pub data_relay: bool,
    /// Its invite codes open new accounts.
    pub signup_enabled: bool,
    /// No more sign-ups once it has this many accounts; `None` = unlimited.
    pub max_accounts: Option<u64>,
    /// A disabled channel takes no sign-ups and grants nothing; its accounts
    /// keep working.
    pub disabled: bool,
    pub created_at: u64,
    pub accounts: u64,
    /// Invite codes that could still be used now.
    pub active_invites: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelCreate {
    pub name: String,
    #[serde(default)]
    pub note: Option<String>,
    #[serde(default)]
    pub data_relay: bool,
    #[serde(default)]
    pub max_accounts: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelPatch {
    /// `null` (or an empty string) clears it.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "double_option"
    )]
    pub note: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data_relay: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signup_enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disabled: Option<bool>,
    /// `null` removes the limit.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "double_option"
    )]
    pub max_accounts: Option<Option<u64>>,
}

/// Creates an invite code for a channel.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InviteCreate {
    /// Sign-ups it allows; `None` = unlimited (the channel's limits still apply).
    #[serde(default)]
    pub max_uses: Option<u64>,
    /// Days it stays valid; `None` = until revoked.
    #[serde(default)]
    pub valid_days: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InviteState {
    Active,
    UsedUp,
    Expired,
    Revoked,
}

impl InviteState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::UsedUp => "used_up",
            Self::Expired => "expired",
            Self::Revoked => "revoked",
        }
    }
}

/// An invite code without the code: it is shown once, when created, and
/// only its hash is kept.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InviteView {
    pub id: String,
    pub channel_id: String,
    pub uses: u64,
    pub max_uses: Option<u64>,
    pub expires_at: Option<u64>,
    pub revoked: bool,
    pub created_at: u64,
    pub state: InviteState,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InviteCreated {
    /// `XXXX-XXXX-XXXX`; shown this once.
    pub code: String,
    pub invite: InviteView,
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
    /// Live figures for the consoles. Older edges send none; older servers
    /// ignore them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stats: Option<EdgeStats>,
}

/// How many clients one relay has connected right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TierClients {
    pub tier: RelayTier,
    pub clients: u64,
}

/// What an edge reports about itself with every heartbeat. Only totals: no
/// figures per account or per client.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EdgeStats {
    /// Seconds since the edge process started.
    pub uptime_secs: u64,
    /// Clients connected to each relay the edge runs.
    #[serde(default)]
    pub clients: Vec<TierClients>,
    /// How long the edge's previous heartbeat took from request to answer,
    /// in milliseconds: the round trip between the edge and this server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub control_rtt_ms: Option<u64>,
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
    /// When the edge process started, from its latest heartbeat. This and
    /// the fields below come from [`EdgeStats`]; older servers and edges
    /// leave them out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<u64>,
    /// Clients connected to each of its relays, as of its latest heartbeat.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub clients: Vec<TierClients>,
    /// Round trip between the edge and the control server, in milliseconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub control_rtt_ms: Option<u64>,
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

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    /// Old clients talk to new servers and new clients to old servers.
    #[test]
    fn channel_fields_are_additive() {
        let old_sign_up: Credentials =
            serde_json::from_str(r#"{"username":"alice","password":"secret pass"}"#).unwrap();
        assert_eq!(old_sign_up.invite_code, None);
        let login = serde_json::to_value(&old_sign_up).unwrap();
        assert!(login.get("inviteCode").is_none());
        let with_code = Credentials {
            invite_code: Some("ABCD-EFGH-JK01".into()),
            ..old_sign_up
        };
        assert_eq!(
            serde_json::to_value(&with_code).unwrap()["inviteCode"],
            "ABCD-EFGH-JK01"
        );

        let key = "7aa95f00ab307937e2086d7a1f4e3c87228ac932a670ec8e6d9102e601467fe2";
        let old_info: ServerInfo = serde_json::from_str(&format!(
            r#"{{"serverKey":"{key}","version":"0.1.0","registration":"closed",
                "relays":{{"signal":[],"data":[]}}}}"#
        ))
        .unwrap();
        assert!(!old_info.invites);

        let old_user: AdminUserView = serde_json::from_str(
            r#"{"id":"u_1","username":"bob","isAdmin":false,"disabled":false,
                "dataRelayAllowed":true,"createdAt":1}"#,
        )
        .unwrap();
        assert_eq!(old_user.data_relay_mode, DataRelayMode::Inherit);
        assert_eq!(old_user.channel, None);
    }

    #[test]
    fn edge_statistics_are_additive() {
        let old_beat: EdgeHeartbeat =
            serde_json::from_str(r#"{"connected":[],"version":"0.1.0"}"#).unwrap();
        assert_eq!(old_beat.stats, None);
        let new_beat = EdgeHeartbeat {
            stats: Some(EdgeStats {
                uptime_secs: 60,
                clients: vec![TierClients {
                    tier: RelayTier::Signal,
                    clients: 3,
                }],
                control_rtt_ms: Some(42),
            }),
            ..old_beat
        };
        let json = serde_json::to_value(&new_beat).unwrap();
        assert_eq!(json["stats"]["clients"][0]["tier"], "signal");
        assert_eq!(json["stats"]["controlRttMs"], 42);
        let old_view: EdgeView = serde_json::from_str(
            r#"{"id":"e_1","name":"east-1","region":null,"relays":[],"enabled":true,
                "online":false,"createdAt":1,"lastSeenAt":null,"version":null}"#,
        )
        .unwrap();
        assert!(old_view.clients.is_empty() && old_view.started_at.is_none());
    }

    #[test]
    fn patches_tell_absent_from_null() {
        let absent: AdminUserPatch = serde_json::from_str("{}").unwrap();
        assert_eq!(absent.channel, None);
        let cleared: AdminUserPatch = serde_json::from_str(r#"{"channel":null}"#).unwrap();
        assert_eq!(cleared.channel, Some(None));
        let moved: AdminUserPatch =
            serde_json::from_str(r#"{"channel":"early","dataRelayMode":"off"}"#).unwrap();
        assert_eq!(moved.channel, Some(Some("early".into())));
        assert_eq!(moved.data_relay_mode, Some(DataRelayMode::Off));
        assert_eq!(
            serde_json::to_string(&cleared).unwrap(),
            r#"{"disabled":null,"isAdmin":null,"channel":null}"#
        );

        let limit: ChannelPatch = serde_json::from_str(r#"{"maxAccounts":null}"#).unwrap();
        assert_eq!(limit.max_accounts, Some(None));
        let untouched: ChannelPatch = serde_json::from_str(r#"{"dataRelay":true}"#).unwrap();
        assert_eq!(untouched.max_accounts, None);
        assert_eq!(untouched.note, None);
    }

    #[test]
    fn relay_modes_read_and_write_lowercase() {
        for mode in [
            DataRelayMode::Inherit,
            DataRelayMode::On,
            DataRelayMode::Off,
        ] {
            assert_eq!(DataRelayMode::parse(mode.as_str()), Some(mode));
            assert_eq!(
                serde_json::to_value(mode).unwrap(),
                serde_json::Value::from(mode.as_str())
            );
        }
        assert_eq!(DataRelayMode::parse(" ON "), Some(DataRelayMode::On));
        assert_eq!(DataRelayMode::parse("yes"), None);
    }
}

#[cfg(test)]
mod relay_compatibility {
    use super::*;
    #[test]
    fn old_signaling_peers_need_no_standby_fields() {
        let addr: DialInfo =
            serde_json::from_str(r#"{"relayUrl":"https://one/","directAddrs":[]}"#)
                .expect("old node");
        assert!(addr.backup_relay_url.is_none());
        let reply: NodeSyncReply = serde_json::from_str(
            r#"{"relays":["https://one/"],"revocations":[],"revocationCursor":0,"serverTime":9}"#,
        )
        .expect("old server");
        assert!(!reply.allow_backup_relay);
        let dial: NodeDial = serde_json::from_value(serde_json::json!({
            "endpointId": crate::routing::DEFAULT_SERVER_KEY,
            "relayUrl": "https://one/",
            "directAddrs": []
        }))
        .expect("old grant");
        assert!(dial.backup_relay_url.is_none());
        assert!(
            serde_json::to_value(dial)
                .expect("legacy shape")
                .get("backupRelayUrl")
                .is_none()
        );
    }
}
