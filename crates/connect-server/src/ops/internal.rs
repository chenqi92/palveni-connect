//! What the internal API does (see [`crate::internal_api`]): the accounts of
//! an identity provider's users, by identity or by account (see
//! [`list_accounts`]), the live relay figures and the data-relay switch, for the
//! operator's own systems on the private network.
//!
//! Views of accounts carry names, platforms, times and service names, never
//! network addresses, tokens or keys.

use palveni_connect_proto::api::{
    AdminUserPatch, DataRelayMode, DeviceKind, RelayDirectory, RelayInfo, RelayTier, ServiceInfo,
    SettingsPatch,
};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};

use super::{ACTIVE_WINDOW_SECS, ONLINE_WINDOW_SECS};
use crate::error::{Error, Result};
use crate::policy;
use crate::store::devices::{self, Device};
use crate::store::internal_tokens::{self, InternalToken};
use crate::store::relay_status::{self, RelayStatus};
use crate::store::{AuditActor, audit, audit_by, identities, settings, users, views};

mod accounts;

pub use accounts::{
    AccountIdentity, AccountPage, AccountPatch, AccountQuery, AccountRemoval, AccountSummary,
    DEFAULT_PAGE_SIZE, MAX_PAGE_SIZE, MAX_SEARCH_CHARS, account, list_accounts, patch_account,
    remove_account,
};

/// The most characters kept of `X-Palveni-Actor`.
pub const MAX_SITE_ACTOR_CHARS: usize = 64;

/// Why the internal API leaves an administrator account alone.
const ADMINISTRATORS_ON_SERVER_ONLY: &str =
    "administrator accounts are changed on the server itself only";

/// `GET /internal/v1/identities/{provider}/{subject}`, and the answer to
/// `PUT` and `PATCH` there.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IdentityAccount {
    pub provider: String,
    pub subject: String,
    pub user_id: String,
    pub username: String,
    /// The registration channel's name.
    pub channel: Option<String>,
    pub data_relay_mode: DataRelayMode,
    /// Whether the account may use the data relay right now: the operator
    /// switch is on, the account is enabled, and its mode allows it (`on`,
    /// or `inherit` with its channel or "open to every account" granting it).
    pub data_relay_effective: bool,
    pub disabled: bool,
    pub created_at: u64,
    /// When the identity was linked to the account.
    pub linked_at: u64,
    /// The latest sign-in with this identity; `null` for an account
    /// provisioned ahead of the first sign-in.
    pub last_sign_in_at: Option<u64>,
    /// App installs.
    pub devices: Vec<AccountDevice>,
    /// Home nodes.
    pub nodes: Vec<AccountNode>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountDevice {
    pub name: String,
    pub platform: Option<String>,
    pub created_at: u64,
    /// When it was last issued a grant (opened or renewed a tunnel).
    pub last_seen_at: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountNode {
    pub name: String,
    pub platform: Option<String>,
    /// Synced within the last 90 seconds.
    pub online: bool,
    pub created_at: u64,
    pub last_seen_at: Option<u64>,
    pub services: Vec<ServiceInfo>,
}

/// `PATCH /internal/v1/identities/{provider}/{subject}`; absent fields stay.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct IdentityPatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data_relay_mode: Option<DataRelayMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disabled: Option<bool>,
}

/// The answer to `DELETE /internal/v1/identities/{provider}/{subject}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IdentityRemoval {
    pub provider: String,
    pub subject: String,
    /// The account the identity signed into.
    pub user_id: String,
    pub removed: Removed,
}

/// What removing an identity took away.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Removed {
    /// The whole account: the identity was its only way in.
    Account,
    /// Only the identity's link: the account keeps its password or its
    /// other linked identities.
    Link,
}

/// `GET /internal/v1/settings`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RelaySwitch {
    /// The operator switch of the data relay.
    pub data_relay_enabled: bool,
    /// Read only here: whether every account set to `inherit` gets the data
    /// relay while the switch is on.
    pub data_relay_open_to_all: bool,
}

/// `PATCH /internal/v1/settings`: the operator switch only.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RelaySwitchPatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data_relay_enabled: Option<bool>,
}

/// `GET /internal/v1/stats`: the figures of the administration overview.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InternalStats {
    pub version: String,
    pub server_time: u64,
    pub data_relay_enabled: bool,
    pub data_relay_open_to_all: bool,
    pub accounts: AccountTotals,
    pub nodes: NodeTotals,
    pub devices: DeviceTotals,
    pub shares: u64,
    /// This server's own relays (when it runs any) first, then every edge.
    pub relays: Vec<RelayStats>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountTotals {
    pub total: u64,
    pub admins: u64,
    pub disabled: u64,
    /// Accounts allowed the data relay by their own mode or their channel.
    pub data_relay_allowed: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NodeTotals {
    pub total: u64,
    /// Synced within the last 90 seconds.
    pub online: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceTotals {
    /// App installs registered.
    pub total: u64,
    /// Issued a grant within the last 15 minutes.
    pub active: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RelayKind {
    /// Run by the control server itself.
    Local,
    /// An edge relay on another machine.
    Edge,
}

/// One relay process: the control server's own relays, or an edge.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RelayStats {
    pub kind: RelayKind,
    /// The edge's id; `null` for the control server's own relays.
    pub id: Option<String>,
    pub name: String,
    pub region: Option<String>,
    /// False for an edge an administrator disabled.
    pub enabled: bool,
    /// False for an edge that was invited but has not joined yet.
    pub joined: bool,
    /// Reported within the last 45 seconds.
    pub online: bool,
    pub version: Option<String>,
    /// While online: when the process started, and how long ago.
    pub started_at: Option<u64>,
    pub uptime_secs: Option<u64>,
    /// The latest report (an edge's heartbeat, or the control server's own
    /// record, written every 10 seconds) and its age.
    pub last_heartbeat_at: Option<u64>,
    pub heartbeat_age_secs: Option<u64>,
    /// Edges: round trip of their heartbeat to the control server.
    pub control_rtt_ms: Option<u64>,
    pub tiers: Vec<RelayTierStats>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RelayTierStats {
    pub tier: RelayTier,
    /// The URL apps and nodes dial (public anyway: every app is told).
    pub url: String,
    /// Clients connected right now; `null` while the relay is not reporting.
    pub clients: Option<u64>,
}

/// Keeps what is safe to record of `X-Palveni-Actor` (the id of the person
/// at the operator's site who made the change): at most
/// [`MAX_SITE_ACTOR_CHARS`] characters, ASCII letters, digits and `._-@:+`,
/// anything else turned into `_`. Nothing left means no actor.
pub fn sanitize_site_actor(value: &str) -> Option<String> {
    let kept: String = value
        .trim()
        .chars()
        .take(MAX_SITE_ACTOR_CHARS)
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '@' | ':' | '+') {
                c
            } else {
                '_'
            }
        })
        .collect();
    (!kept.is_empty()).then_some(kept)
}

/// How the audit log names an internal API caller:
/// `internal:<token label>`, or `internal:<token label>/<site actor>`.
pub fn actor_label(token: &InternalToken, site_actor: Option<&str>) -> String {
    match site_actor {
        Some(actor) => format!("internal:{}/{actor}", token.label),
        None => format!("internal:{}", token.label),
    }
}

fn device_view(device: &Device) -> AccountDevice {
    AccountDevice {
        name: device.name.clone(),
        platform: device.platform.clone(),
        created_at: device.created_at,
        last_seen_at: device.last_seen_at,
    }
}

fn node_view(node: &Device, now: u64) -> AccountNode {
    AccountNode {
        name: node.name.clone(),
        platform: node.platform.clone(),
        online: node
            .last_seen_at
            .is_some_and(|seen| now.saturating_sub(seen) <= ONLINE_WINDOW_SECS),
        created_at: node.created_at,
        last_seen_at: node.last_seen_at,
        services: node.services.clone(),
    }
}

/// The account an identity signs into, or [`Error::NotFound`].
pub fn identity_account(
    c: &Connection,
    provider: &str,
    subject: &str,
    now: u64,
) -> Result<IdentityAccount> {
    let link = identities::get(c, provider, subject)?.ok_or(Error::NotFound)?;
    let user = users::by_id(c, &link.user_id)?.ok_or(Error::NotFound)?;
    let settings = settings::load(c)?;
    let devices = devices::list_by_kind(c, &user.id, DeviceKind::Client)?
        .iter()
        .map(device_view)
        .collect();
    let nodes = devices::list_by_kind(c, &user.id, DeviceKind::Node)?
        .iter()
        .map(|node| node_view(node, now))
        .collect();
    Ok(IdentityAccount {
        provider: provider.to_owned(),
        subject: subject.to_owned(),
        data_relay_effective: policy::data_relay_entitled(&settings, &user),
        user_id: user.id,
        username: user.username,
        channel: user.channel_name,
        data_relay_mode: user.data_relay_mode,
        disabled: user.disabled,
        created_at: user.created_at,
        linked_at: link.created_at,
        last_sign_in_at: link.last_seen_at,
        devices,
        nodes,
    })
}

/// Changes the data-relay mode or the disabled flag of the account an
/// identity signs into, as an administrator's change would (disabling ends
/// its sessions and tunnels). Administrator accounts are changed on the
/// server only.
pub fn patch_identity(
    c: &mut Connection,
    actor: AuditActor<'_>,
    provider: &str,
    subject: &str,
    patch: &IdentityPatch,
    now: u64,
) -> Result<IdentityAccount> {
    let link = identities::get(c, provider, subject)?.ok_or(Error::NotFound)?;
    let user = users::by_id(c, &link.user_id)?.ok_or(Error::NotFound)?;
    if user.is_admin {
        return Err(Error::forbidden(ADMINISTRATORS_ON_SERVER_ONLY));
    }
    if *patch != IdentityPatch::default() {
        let changes = AdminUserPatch {
            disabled: patch.disabled,
            data_relay_mode: patch.data_relay_mode,
            ..AdminUserPatch::default()
        };
        super::patch_user_by(c, actor, &user.id, &changes, now)?;
    }
    identity_account(c, provider, subject, now)
}

/// Removes an identity, for when the person is gone at the identity
/// provider. When the identity is the only way into its account (the account
/// has no password and no other linked identity), the account is deleted
/// with everything in it, as [`super::delete_account`] deletes it, and its
/// devices and nodes lose access at once; a disabled account is deleted too.
/// Otherwise only the link goes, and the account keeps its other ways in.
/// Administrator accounts are changed on the server only.
pub fn remove_identity(
    c: &mut Connection,
    actor: AuditActor<'_>,
    provider: &str,
    subject: &str,
    now: u64,
) -> Result<IdentityRemoval> {
    let tx = c.transaction()?;
    crate::store::family::forget_site(&tx, provider, subject, actor, now)?;
    let Some(link) = identities::get(&tx, provider, subject)? else {
        // A site user can manage a household without ever signing into Connect.
        tx.commit()?;
        return Err(Error::NotFound);
    };
    let user = users::by_id(&tx, &link.user_id)?.ok_or(Error::NotFound)?;
    if user.is_admin {
        return Err(Error::forbidden(ADMINISTRATORS_ON_SERVER_ONLY));
    }
    let only_way_in = user.password_hash == super::identities::NO_PASSWORD
        && identities::list_for_user(&tx, &user.id)?.len() <= 1;
    let removed = if only_way_in {
        super::delete_account_by(&tx, actor, &user, now)?;
        Removed::Account
    } else {
        identities::unlink_subject(&tx, provider, subject)?;
        audit_by(
            &tx,
            now,
            actor,
            "identity.unlink",
            &format!("{} {provider}", user.id),
        )?;
        Removed::Link
    };
    tx.commit()?;
    Ok(IdentityRemoval {
        provider: provider.to_owned(),
        subject: subject.to_owned(),
        user_id: user.id,
        removed,
    })
}

pub fn relay_switch(c: &Connection) -> Result<RelaySwitch> {
    let current = settings::load(c)?;
    Ok(RelaySwitch {
        data_relay_enabled: current.data_relay_enabled,
        data_relay_open_to_all: current.data_relay_open_to_all,
    })
}

pub fn set_relay_switch(
    c: &Connection,
    actor: AuditActor<'_>,
    patch: &RelaySwitchPatch,
    now: u64,
) -> Result<RelaySwitch> {
    if patch.data_relay_enabled.is_some() {
        let changes = SettingsPatch {
            data_relay_enabled: patch.data_relay_enabled,
            ..SettingsPatch::default()
        };
        super::update_settings_by(c, actor, &changes, now)?;
    }
    relay_switch(c)
}

fn tier_entries(own: &RelayDirectory) -> Vec<(RelayTier, &RelayInfo)> {
    own.signal
        .iter()
        .map(|relay| (RelayTier::Signal, relay))
        .chain(own.data.iter().map(|relay| (RelayTier::Data, relay)))
        .collect()
}

fn local_relays(
    own: &RelayDirectory,
    status: Option<&RelayStatus>,
    now: u64,
) -> Option<RelayStats> {
    let tiers = tier_entries(own);
    let (_, first) = tiers.first()?;
    let online = status.is_some_and(|status| status.fresh(now));
    let live = status.filter(|_| online);
    Some(RelayStats {
        kind: RelayKind::Local,
        id: None,
        name: first.name.clone(),
        region: first.region.clone(),
        enabled: true,
        joined: true,
        online,
        version: Some(env!("CARGO_PKG_VERSION").to_owned()),
        started_at: live.and_then(|status| status.started_at),
        uptime_secs: live
            .and_then(|status| status.started_at)
            .map(|started| now.saturating_sub(started)),
        last_heartbeat_at: status.map(|status| status.reported_at),
        heartbeat_age_secs: status.map(|status| now.saturating_sub(status.reported_at)),
        control_rtt_ms: None,
        tiers: tiers
            .iter()
            .map(|(tier, relay)| RelayTierStats {
                tier: *tier,
                url: relay.url.clone(),
                clients: live.and_then(|status| match tier {
                    RelayTier::Signal => status.signal_clients,
                    RelayTier::Data => status.data_clients,
                }),
            })
            .collect(),
    })
}

/// Live figures: accounts, nodes, devices, and every relay with its clients,
/// heartbeat age, uptime, round trip and version. `own` lists this server's
/// relays.
pub fn stats(c: &Connection, own: &RelayDirectory, now: u64) -> Result<InternalStats> {
    let current = settings::load(c)?;
    let counts = views::counts(
        c,
        now.saturating_sub(ONLINE_WINDOW_SECS),
        now.saturating_sub(ACTIVE_WINDOW_SECS),
    )?;
    let local = relay_status::get(c, relay_status::LOCAL)?;
    let mut relays: Vec<RelayStats> = local_relays(own, local.as_ref(), now).into_iter().collect();
    for edge in super::edges::list(c, now)? {
        let online = edge.enabled && edge.online;
        let started_at = edge.started_at.filter(|_| online);
        relays.push(RelayStats {
            kind: RelayKind::Edge,
            joined: !edge.relays.is_empty(),
            tiers: edge
                .relays
                .iter()
                .map(|relay| RelayTierStats {
                    tier: relay.tier,
                    url: relay.url.clone(),
                    clients: edge
                        .clients
                        .iter()
                        .find(|entry| entry.tier == relay.tier)
                        .map(|entry| entry.clients)
                        .filter(|_| online),
                })
                .collect(),
            id: Some(edge.id),
            name: edge.name,
            region: edge.region,
            enabled: edge.enabled,
            online,
            version: edge.version,
            started_at,
            uptime_secs: started_at.map(|started| now.saturating_sub(started)),
            last_heartbeat_at: edge.last_seen_at,
            heartbeat_age_secs: edge.last_seen_at.map(|seen| now.saturating_sub(seen)),
            control_rtt_ms: edge.control_rtt_ms.filter(|_| online),
        });
    }
    Ok(InternalStats {
        version: env!("CARGO_PKG_VERSION").to_owned(),
        server_time: now,
        data_relay_enabled: current.data_relay_enabled,
        data_relay_open_to_all: current.data_relay_open_to_all,
        accounts: AccountTotals {
            total: counts.users,
            admins: counts.admins,
            disabled: counts.disabled,
            data_relay_allowed: counts.data_relay_allowed,
        },
        nodes: NodeTotals {
            total: counts.nodes,
            online: counts.nodes_online,
        },
        devices: DeviceTotals {
            total: counts.clients,
            active: counts.clients_active,
        },
        shares: counts.shares,
        relays,
    })
}

// ----------------------------------------------------------------- tokens

/// Creates a service token (`palveni-connect internal-token create`).
/// Returns it with the secret, which is shown once and not kept.
pub fn create_token(c: &Connection, label: &str, now: u64) -> Result<(InternalToken, String)> {
    let (token, secret) = internal_tokens::create(c, label, now)?;
    audit(
        c,
        now,
        None,
        "internal_token.create",
        &format!("{} {}", token.id, token.label),
    )?;
    Ok((token, secret))
}

/// Revokes a service token by id or by the label of an active one.
pub fn revoke_token(c: &Connection, id_or_label: &str, now: u64) -> Result<InternalToken> {
    let token = internal_tokens::find(c, id_or_label)?.ok_or(Error::NotFound)?;
    if !internal_tokens::revoke(c, &token.id, now)? {
        return Err(Error::invalid(format!(
            "token {} ({}) is already revoked",
            token.id, token.label
        )));
    }
    audit(
        c,
        now,
        None,
        "internal_token.revoke",
        &format!("{} {}", token.id, token.label),
    )?;
    internal_tokens::by_id(c, &token.id)?.ok_or(Error::NotFound)
}
