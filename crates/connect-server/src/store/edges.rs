//! Edge relays: relays that run on other machines (other regions) and ask
//! this server whom to admit.
//!
//! An administrator invites an edge by name; the invitation is a one-time
//! `pcj_` token. The edge joins with it once, fixing its relay URLs, and
//! receives a `pce_` bearer token for its heartbeat and admission calls.

use palveni_connect_proto::api::{EdgeRelay, EdgeView, RelayTier};
use rusqlite::{Connection, OptionalExtension, Row, params};

use crate::error::{Error, Result, conflict_on_unique};
use crate::store::{new_id, new_secret, secret_hash};

pub const INVITE_TTL_SECS: u64 = 24 * 3600;
/// An edge that has not sent a heartbeat for this long is left out of the
/// relay directory.
pub const ONLINE_WINDOW_SECS: u64 = 45;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edge {
    pub id: String,
    pub name: String,
    pub region: Option<String>,
    pub relays: Vec<EdgeRelay>,
    pub enabled: bool,
    pub joined: bool,
    pub created_at: u64,
    pub last_seen_at: Option<u64>,
    pub version: Option<String>,
}

impl Edge {
    pub fn online(&self, now: u64) -> bool {
        self.joined
            && self
                .last_seen_at
                .is_some_and(|seen| now.saturating_sub(seen) <= ONLINE_WINDOW_SECS)
    }

    pub fn view(&self, now: u64) -> EdgeView {
        EdgeView {
            id: self.id.clone(),
            name: self.name.clone(),
            region: self.region.clone(),
            relays: self.relays.clone(),
            enabled: self.enabled,
            online: self.online(now),
            created_at: self.created_at,
            last_seen_at: self.last_seen_at,
            version: self.version.clone(),
            started_at: None,
            clients: Vec::new(),
            control_rtt_ms: None,
        }
    }

    pub fn relay_url(&self, tier: RelayTier) -> Option<&str> {
        self.relays
            .iter()
            .find(|relay| relay.tier == tier)
            .map(|relay| relay.url.as_str())
    }
}

const COLUMNS: &str =
    "id, name, region, relays_json, enabled, status, created_at, last_seen_at, version";

fn from_row(row: &Row<'_>) -> rusqlite::Result<Edge> {
    let relays: String = row.get(3)?;
    let relays = serde_json::from_str(&relays).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(3, rusqlite::types::Type::Text, e.into())
    })?;
    Ok(Edge {
        id: row.get(0)?,
        name: row.get(1)?,
        region: row.get(2)?,
        relays,
        enabled: row.get(4)?,
        joined: row.get::<_, String>(5)? == "joined",
        created_at: row.get(6)?,
        last_seen_at: row.get(7)?,
        version: row.get(8)?,
    })
}

pub fn validate_label(what: &str, label: &str) -> Result<()> {
    let ok = (1..=32).contains(&label.len())
        && label
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b == b'.');
    if ok {
        Ok(())
    } else {
        Err(Error::invalid(format!(
            "{what} must be 1-32 characters of letters, digits, '-', '_' or '.'"
        )))
    }
}

/// Creates an invitation and returns the one-time join token.
pub fn invite(
    c: &Connection,
    name: &str,
    region: Option<&str>,
    now: u64,
) -> Result<(Edge, String, u64)> {
    validate_label("name", name)?;
    if let Some(region) = region {
        validate_label("region", region)?;
    }
    let token = new_secret("pcj")?;
    let expires_at = now + INVITE_TTL_SECS;
    let id = new_id("e");
    c.execute(
        "INSERT INTO edges (id, name, region, relays_json, enabled, status, invite_hash,
                            invite_expires_at, created_at)
         VALUES (?1, ?2, ?3, '[]', 1, 'invited', ?4, ?5, ?6)",
        params![id, name, region, secret_hash(&token), expires_at, now],
    )
    .map_err(|e| conflict_on_unique(e, "an edge with this name already exists"))?;
    let edge = by_id(c, &id)?.ok_or_else(|| Error::internal("edge vanished"))?;
    Ok((edge, token, expires_at))
}

/// Redeems an invitation. Returns the edge and its bearer token.
pub fn join(
    c: &Connection,
    join_token: &str,
    relays: &[EdgeRelay],
    version: &str,
    now: u64,
) -> Result<(Edge, String)> {
    let id: Option<String> = c
        .query_row(
            "SELECT id FROM edges
             WHERE invite_hash = ?1 AND status = 'invited' AND invite_expires_at > ?2",
            params![secret_hash(join_token), now],
            |row| row.get(0),
        )
        .optional()?;
    let id = id.ok_or(Error::Unauthorized)?;
    let token = new_secret("pce")?;
    let relays_json = serde_json::to_string(relays).map_err(Error::internal)?;
    c.execute(
        "UPDATE edges SET status = 'joined', invite_hash = NULL, invite_expires_at = NULL,
                token_hash = ?2, relays_json = ?3, last_seen_at = ?4, version = ?5
         WHERE id = ?1",
        params![id, secret_hash(&token), relays_json, now, version],
    )?;
    let edge = by_id(c, &id)?.ok_or_else(|| Error::internal("edge vanished"))?;
    Ok((edge, token))
}

/// The joined edge behind a bearer token, enabled or not.
pub fn by_token(c: &Connection, token: &str) -> Result<Option<Edge>> {
    Ok(c.query_row(
        &format!("SELECT {COLUMNS} FROM edges WHERE token_hash = ?1 AND status = 'joined'"),
        [secret_hash(token)],
        from_row,
    )
    .optional()?)
}

pub fn by_id(c: &Connection, id: &str) -> Result<Option<Edge>> {
    Ok(c.query_row(
        &format!("SELECT {COLUMNS} FROM edges WHERE id = ?1"),
        [id],
        from_row,
    )
    .optional()?)
}

pub fn by_name(c: &Connection, name: &str) -> Result<Option<Edge>> {
    Ok(c.query_row(
        &format!("SELECT {COLUMNS} FROM edges WHERE name = ?1"),
        [name],
        from_row,
    )
    .optional()?)
}

pub fn list(c: &Connection) -> Result<Vec<Edge>> {
    let mut statement = c.prepare(&format!("SELECT {COLUMNS} FROM edges ORDER BY name"))?;
    let edges = statement
        .query_map([], from_row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(edges)
}

pub fn heartbeat(c: &Connection, id: &str, version: &str, now: u64) -> Result<()> {
    c.execute(
        "UPDATE edges SET last_seen_at = ?2, version = ?3 WHERE id = ?1",
        params![id, now, version],
    )?;
    Ok(())
}

pub fn set_enabled(c: &Connection, id: &str, enabled: bool) -> Result<bool> {
    Ok(c.execute(
        "UPDATE edges SET enabled = ?2 WHERE id = ?1",
        params![id, enabled],
    )? == 1)
}

pub fn remove(c: &Connection, id: &str) -> Result<bool> {
    Ok(c.execute("DELETE FROM edges WHERE id = ?1", [id])? == 1)
}

/// Drops invitations nobody redeemed.
pub fn prune(c: &Connection, now: u64) -> Result<usize> {
    Ok(c.execute(
        "DELETE FROM edges WHERE status = 'invited' AND invite_expires_at <= ?1",
        [now],
    )?)
}
