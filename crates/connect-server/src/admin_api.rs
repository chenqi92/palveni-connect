//! Read-only administration endpoints for the web console, beyond accounts,
//! settings and edges. Like every `/v1/admin/*` endpoint they exist only with
//! `[api] admin` and answer administrators only.

use std::sync::Arc;

use axum::extract::{Query, State};
use axum::routing::get;
use axum::{Json, Router};
use palveni_connect_proto::EndpointKey;
use palveni_connect_proto::api::{RelayDirectory, ServiceInfo, Settings};
use palveni_connect_proto::time::unix_now;
use serde::{Deserialize, Serialize};

use crate::api::{AdminUser, ApiError, AppState};
use crate::ops;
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
    pub clients: u64,
    pub shares: u64,
    pub edges: EdgeCounts,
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
            let counts = views::counts(c, now.saturating_sub(ops::ONLINE_WINDOW_SECS))?;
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
                shares: counts.shares,
                edges: EdgeCounts {
                    total: count(&|_| true),
                    // Joined and enabled: an unredeemed invitation is no relay yet.
                    enabled: count(&|edge| edge.enabled && !edge.relays.is_empty()),
                    online: count(&|edge| edge.enabled && edge.online),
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
                })
                .collect::<Vec<_>>())
        })
        .await?;
    Ok(Json(rows))
}
