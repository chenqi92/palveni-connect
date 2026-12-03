//! Read-only queries for the administration views (console and web console).

use palveni_connect_proto::api::ServiceInfo;
use rusqlite::{Connection, Row};

use crate::error::Result;

/// Totals shown on the overview pages.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Counts {
    pub users: u64,
    pub admins: u64,
    pub disabled: u64,
    /// Accounts with an allowance of their own or through their channel
    /// (see [`crate::store::users::User::data_relay_allowed`]).
    pub data_relay_allowed: u64,
    pub nodes: u64,
    pub nodes_online: u64,
    pub clients: u64,
    /// App devices that were issued a grant recently (an open tunnel renews
    /// its grant every few minutes).
    pub clients_active: u64,
    pub shares: u64,
}

/// `online_since`: nodes that synced at or after this time count as online.
/// `active_since`: app devices issued a grant at or after this time count
/// as active.
pub fn counts(c: &Connection, online_since: u64, active_since: u64) -> Result<Counts> {
    Ok(c.query_row(
        "SELECT
            (SELECT COUNT(*) FROM users),
            (SELECT COUNT(*) FROM users WHERE is_admin = 1),
            (SELECT COUNT(*) FROM users WHERE disabled = 1),
            (SELECT COUNT(*) FROM users u LEFT JOIN channels ch ON ch.id = u.channel_id
                WHERE u.data_relay_mode = 'on'
                   OR (u.data_relay_mode = 'inherit' AND ch.data_relay = 1 AND ch.disabled = 0)),
            (SELECT COUNT(*) FROM devices WHERE kind = 'node'),
            (SELECT COUNT(*) FROM devices WHERE kind = 'node' AND last_seen_at >= ?1),
            (SELECT COUNT(*) FROM devices WHERE kind = 'client'),
            (SELECT COUNT(*) FROM devices WHERE kind = 'client' AND last_seen_at >= ?2),
            (SELECT COUNT(*) FROM shares)",
        [online_since, active_since],
        |row| {
            Ok(Counts {
                users: row.get(0)?,
                admins: row.get(1)?,
                disabled: row.get(2)?,
                data_relay_allowed: row.get(3)?,
                nodes: row.get(4)?,
                nodes_online: row.get(5)?,
                clients: row.get(6)?,
                clients_active: row.get(7)?,
                shares: row.get(8)?,
            })
        },
    )?)
}

/// A home node with its owner, for listings across all accounts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeRow {
    pub id: String,
    pub name: String,
    pub platform: Option<String>,
    pub owner_id: String,
    pub owner_name: String,
    pub created_at: u64,
    pub last_seen_at: Option<u64>,
    pub services: Vec<ServiceInfo>,
    /// The relay the node last reported as its home.
    pub relay_url: Option<String>,
}

impl NodeRow {
    pub fn online(&self, online_since: u64) -> bool {
        self.last_seen_at.is_some_and(|seen| seen >= online_since)
    }
}

fn node_row(row: &Row<'_>) -> rusqlite::Result<NodeRow> {
    let services = row
        .get::<_, Option<String>>(7)?
        .and_then(|json| serde_json::from_str::<Vec<ServiceInfo>>(&json).ok())
        .unwrap_or_default();
    Ok(NodeRow {
        id: row.get(0)?,
        name: row.get(1)?,
        platform: row.get(2)?,
        owner_id: row.get(3)?,
        owner_name: row.get(4)?,
        created_at: row.get(5)?,
        last_seen_at: row.get(6)?,
        services,
        relay_url: row.get(8)?,
    })
}

/// Every home node, by owner then name.
pub fn nodes(c: &Connection) -> Result<Vec<NodeRow>> {
    let mut statement = c.prepare(
        "SELECT d.id, d.name, d.platform, d.user_id, u.username, d.created_at, d.last_seen_at,
                d.services_json, d.relay_url
         FROM devices d JOIN users u ON u.id = d.user_id
         WHERE d.kind = 'node'
         ORDER BY u.username COLLATE NOCASE, d.name COLLATE NOCASE",
    )?;
    let rows = statement
        .query_map([], node_row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// An audit record with the actor's current name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditRow {
    pub at: u64,
    pub actor_id: Option<String>,
    pub actor_name: Option<String>,
    pub action: String,
    pub detail: Option<String>,
    /// Who made it when that was not an account here, such as an internal
    /// API token (`internal:<label>[/<site user>]`).
    pub actor_label: Option<String>,
}

/// The most recent audit records, newest first.
pub fn audit(c: &Connection, limit: usize) -> Result<Vec<AuditRow>> {
    let mut statement = c.prepare(
        "SELECT a.at, a.user_id, u.username, a.action, a.detail, a.actor
         FROM audit a LEFT JOIN users u ON u.id = a.user_id
         ORDER BY a.seq DESC LIMIT ?1",
    )?;
    let rows = statement
        .query_map([i64::try_from(limit).unwrap_or(i64::MAX)], |row| {
            Ok(AuditRow {
                at: row.get(0)?,
                actor_id: row.get(1)?,
                actor_name: row.get(2)?,
                action: row.get(3)?,
                detail: row.get(4)?,
                actor_label: row.get(5)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}
