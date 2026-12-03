//! Administration endpoints for the web console beyond accounts, settings
//! and edges: read-only views, and registration channels with their invite
//! codes. Like every `/v1/admin/*` endpoint they exist only with
//! `[api] admin` and answer administrators only.

use std::sync::Arc;

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{delete, get, patch};
use axum::{Json, Router};
use palveni_connect_proto::EndpointKey;
use palveni_connect_proto::api::{
    ChannelCreate, ChannelPatch, ChannelView, InviteCreate, InviteCreated, InviteView,
    RelayDirectory, ServiceInfo, Settings, TierClients,
};
use palveni_connect_proto::time::unix_now;
use serde::{Deserialize, Serialize};

use crate::api::{AdminUser, ApiError, ApiJson, AppState};
use crate::ops;
use crate::store::relay_status;
use crate::store::{settings, views};

/// The most audit records one request returns.
pub const MAX_AUDIT: usize = 500;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountCounts {
    pub total: u64,
    pub admins: u64,
    pub disabled: u64,
    pub data_relay_allowed: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NodeCounts {
    pub total: u64,
    pub online: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EdgeCounts {
    /// Every edge, invited ones included.
    pub total: u64,
    /// Joined and enabled.
    pub enabled: u64,
    pub online: u64,
}

/// The control server's own relays, live.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalRelaysView {
    pub version: String,
    /// When this server process started.
    pub started_at: Option<u64>,
    /// When it last recorded the figures below (every ten seconds).
    pub reported_at: Option<u64>,
    /// Clients connected to each relay it runs (none listed: it runs none).
    pub clients: Vec<TierClients>,
}

/// `GET /v1/admin/overview`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OverviewView {
    pub version: String,
    pub server_key: EndpointKey,
    pub settings: Settings,
    /// Relays available right now (this server's and live edges').
    pub relays: RelayDirectory,
    pub accounts: AccountCounts,
    pub nodes: NodeCounts,
    /// App devices registered.
    pub clients: u64,
    /// App devices issued a grant within the last
    /// [`ops::ACTIVE_WINDOW_SECS`] seconds.
    pub clients_active: u64,
    pub shares: u64,
    pub edges: EdgeCounts,
    pub local_relays: LocalRelaysView,
}

/// One entry of `GET /v1/admin/nodes`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdminNodeView {
    pub id: String,
    pub name: String,
    pub platform: Option<String>,
    pub owner_id: String,
    pub owner_name: String,
    pub online: bool,
    pub created_at: u64,
    pub last_seen_at: Option<u64>,
    pub services: Vec<ServiceInfo>,
    /// The relay the node last reported as its home.
    pub relay_url: Option<String>,
}

/// One entry of `GET /v1/admin/audit`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuditView {
    pub at: u64,
    pub actor_id: Option<String>,
    pub actor_name: Option<String>,
    pub action: String,
    pub detail: Option<String>,
    /// Who made it when that was not an account here, such as an internal
    /// API token: `internal:<label>[/<site user>]`. Older servers leave it out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actor: Option<String>,
}

#[derive(Debug, Deserialize)]
struct AuditQuery {
    limit: Option<usize>,
}

pub fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/v1/admin/overview", get(overview))
        .route("/v1/admin/nodes", get(nodes))
        .route("/v1/admin/audit", get(audit))
        .route(
            "/v1/admin/channels",
            get(list_channels).post(create_channel),
        )
        .route("/v1/admin/channels/{id}", patch(patch_channel))
        .route(
            "/v1/admin/channels/{id}/invites",
            get(list_invites).post(create_invite),
        )
        .route("/v1/admin/invites/{id}", delete(revoke_invite))
}

type Shared = State<Arc<AppState>>;

async fn overview(State(state): Shared, _: AdminUser) -> Result<Json<OverviewView>, ApiError> {
    let own = state.relays.clone();
    let server_key = state.server_key.public();
    let view = state
        .store
        .call(move |c| {
            let now = unix_now();
            let settings = settings::load(c)?;
            let relays = ops::current_relays(c, &own, &settings, now)?;
            let counts = views::counts(
                c,
                now.saturating_sub(ops::ONLINE_WINDOW_SECS),
                now.saturating_sub(ops::ACTIVE_WINDOW_SECS),
            )?;
            let local = relay_status::get(c, relay_status::LOCAL)?;
            let edges = ops::edges::list(c, now)?;
            let count = |keep: &dyn Fn(&palveni_connect_proto::api::EdgeView) -> bool| {
                u64::try_from(edges.iter().filter(|edge| keep(edge)).count()).unwrap_or(u64::MAX)
            };
            Ok(OverviewView {
                version: env!("CARGO_PKG_VERSION").to_owned(),
                server_key,
                relays,
                accounts: AccountCounts {
                    total: counts.users,
                    admins: counts.admins,
                    disabled: counts.disabled,
                    data_relay_allowed: counts.data_relay_allowed,
                },
                nodes: NodeCounts {
                    total: counts.nodes,
                    online: counts.nodes_online,
                },
                clients: counts.clients,
                clients_active: counts.clients_active,
                shares: counts.shares,
                edges: EdgeCounts {
                    total: count(&|_| true),
                    // Joined and enabled: an unredeemed invitation is no relay yet.
                    enabled: count(&|edge| edge.enabled && !edge.relays.is_empty()),
                    online: count(&|edge| edge.enabled && edge.online),
                },
                local_relays: LocalRelaysView {
                    version: env!("CARGO_PKG_VERSION").to_owned(),
                    started_at: local.as_ref().and_then(|status| status.started_at),
                    reported_at: local.as_ref().map(|status| status.reported_at),
                    clients: local.map(|status| status.clients()).unwrap_or_default(),
                },
                settings,
            })
        })
        .await?;
    Ok(Json(view))
}

async fn nodes(State(state): Shared, _: AdminUser) -> Result<Json<Vec<AdminNodeView>>, ApiError> {
    let rows = state
        .store
        .call(|c| {
            let online_since = unix_now().saturating_sub(ops::ONLINE_WINDOW_SECS);
            Ok(views::nodes(c)?
                .into_iter()
                .map(|node| AdminNodeView {
                    online: node.online(online_since),
                    id: node.id,
                    name: node.name,
                    platform: node.platform,
                    owner_id: node.owner_id,
                    owner_name: node.owner_name,
                    created_at: node.created_at,
                    last_seen_at: node.last_seen_at,
                    services: node.services,
                    relay_url: node.relay_url,
                })
                .collect::<Vec<_>>())
        })
        .await?;
    Ok(Json(rows))
}

async fn audit(
    State(state): Shared,
    _: AdminUser,
    Query(query): Query<AuditQuery>,
) -> Result<Json<Vec<AuditView>>, ApiError> {
    let limit = query.limit.unwrap_or(100).clamp(1, MAX_AUDIT);
    let rows = state
        .store
        .call(move |c| {
            Ok(views::audit(c, limit)?
                .into_iter()
                .map(|row| AuditView {
                    at: row.at,
                    actor_id: row.actor_id,
                    actor_name: row.actor_name,
                    action: row.action,
                    detail: row.detail,
                    actor: row.actor_label,
                })
                .collect::<Vec<_>>())
        })
        .await?;
    Ok(Json(rows))
}

// --------------------------------------------------------------- channels

async fn list_channels(
    State(state): Shared,
    _: AdminUser,
) -> Result<Json<Vec<ChannelView>>, ApiError> {
    Ok(Json(
        state
            .store
            .call(|c| ops::channels::list(c, unix_now()))
            .await?,
    ))
}

async fn create_channel(
    State(state): Shared,
    AdminUser(admin): AdminUser,
    ApiJson(body): ApiJson<ChannelCreate>,
) -> Result<Json<ChannelView>, ApiError> {
    let channel = state
        .store
        .call(move |c| ops::channels::create(c, Some(&admin.id), &body, unix_now()))
        .await?;
    Ok(Json(channel))
}

/// `id` is a channel id or name.
async fn patch_channel(
    State(state): Shared,
    AdminUser(admin): AdminUser,
    Path(channel): Path<String>,
    ApiJson(body): ApiJson<ChannelPatch>,
) -> Result<Json<ChannelView>, ApiError> {
    let channel = state
        .store
        .call(move |c| ops::channels::patch(c, Some(&admin.id), &channel, &body, unix_now()))
        .await?;
    // The channel's relay policy may have changed for all its accounts.
    state.access_changed.notify_one();
    Ok(Json(channel))
}

async fn list_invites(
    State(state): Shared,
    _: AdminUser,
    Path(channel): Path<String>,
) -> Result<Json<Vec<InviteView>>, ApiError> {
    Ok(Json(
        state
            .store
            .call(move |c| ops::channels::invites(c, &channel, unix_now()))
            .await?,
    ))
}

/// The reply carries the code; it is not stored and cannot be read again.
async fn create_invite(
    State(state): Shared,
    AdminUser(admin): AdminUser,
    Path(channel): Path<String>,
    ApiJson(body): ApiJson<InviteCreate>,
) -> Result<Json<InviteCreated>, ApiError> {
    Ok(Json(
        state
            .store
            .call(move |c| {
                ops::channels::create_invite(c, Some(&admin.id), &channel, &body, unix_now())
            })
            .await?,
    ))
}

/// Revokes an invite (it stays listed as revoked).
async fn revoke_invite(
    State(state): Shared,
    AdminUser(admin): AdminUser,
    Path(invite): Path<String>,
) -> Result<StatusCode, ApiError> {
    state
        .store
        .call(move |c| ops::channels::revoke_invite(c, Some(&admin.id), &invite, unix_now()))
        .await?;
    Ok(StatusCode::NO_CONTENT)
}
