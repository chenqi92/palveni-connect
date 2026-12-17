//! Devices: app installs (`client`) and home nodes (`node`).

use palveni_connect_proto::EndpointKey;
use palveni_connect_proto::api::{DeviceKind, DeviceView, ServiceInfo};
use rusqlite::{Connection, OptionalExtension, Row, params};

use crate::error::{Error, Result, conflict_on_unique};
use crate::store::new_id;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Device {
    pub id: String,
    pub user_id: String,
    pub kind: DeviceKind,
    pub endpoint: EndpointKey,
    pub name: String,
    pub platform: Option<String>,
    pub created_at: u64,
    pub last_seen_at: Option<u64>,
    /// The home relay a node last reported, one this server lists. Nothing
    /// else about where a node is gets stored: no network addresses.
    pub relay_url: Option<String>,
    /// Latest services a node published.
    pub services: Vec<ServiceInfo>,
}

impl Device {
    pub fn view(&self) -> DeviceView {
        DeviceView {
            id: self.id.clone(),
            kind: self.kind,
            endpoint_id: self.endpoint,
            name: self.name.clone(),
            platform: self.platform.clone(),
            created_at: self.created_at,
            last_seen_at: self.last_seen_at,
        }
    }

    pub fn is_node(&self) -> bool {
        self.kind == DeviceKind::Node
    }
}

const COLUMNS: &str = "id, user_id, kind, endpoint_id, name, platform, created_at, \
                       last_seen_at, relay_url, services_json";

fn kind_text(kind: DeviceKind) -> &'static str {
    match kind {
        DeviceKind::Client => "client",
        DeviceKind::Node => "node",
    }
}

fn from_row(row: &Row<'_>) -> rusqlite::Result<Device> {
    let conversion = |index: usize, error: String| {
        rusqlite::Error::FromSqlConversionFailure(index, rusqlite::types::Type::Text, error.into())
    };
    let kind = match row.get::<_, String>(2)?.as_str() {
        "client" => DeviceKind::Client,
        "node" => DeviceKind::Node,
        other => return Err(conversion(2, format!("unknown device kind {other}"))),
    };
    let endpoint: String = row.get(3)?;
    let endpoint = endpoint
        .parse::<EndpointKey>()
        .map_err(|e| conversion(3, e.to_string()))?;
    let services = row
        .get::<_, Option<String>>(9)?
        .map(|json| serde_json::from_str::<Vec<ServiceInfo>>(&json))
        .transpose()
        .map_err(|e| conversion(9, e.to_string()))?
        .unwrap_or_default();
    Ok(Device {
        id: row.get(0)?,
        user_id: row.get(1)?,
        kind,
        endpoint,
        name: row.get(4)?,
        platform: row.get(5)?,
        created_at: row.get(6)?,
        last_seen_at: row.get(7)?,
        relay_url: row.get(8)?,
        services,
    })
}

pub fn validate_name(name: &str) -> Result<()> {
    let chars = name.trim().chars().count();
    if (1..=64).contains(&chars) && !name.chars().any(char::is_control) {
        Ok(())
    } else {
        Err(Error::invalid(
            "device names have 1-64 printable characters",
        ))
    }
}

#[allow(clippy::too_many_arguments)]
pub fn insert(
    c: &Connection,
    user_id: &str,
    kind: DeviceKind,
    endpoint: &EndpointKey,
    name: &str,
    platform: Option<&str>,
    token_hash: Option<&str>,
    now: u64,
) -> Result<Device> {
    validate_name(name)?;
    let platform = platform
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(|p| p.chars().take(32).collect::<String>());
    let device = Device {
        id: new_id("d"),
        user_id: user_id.to_owned(),
        kind,
        endpoint: *endpoint,
        name: name.trim().to_owned(),
        platform,
        created_at: now,
        last_seen_at: None,
        relay_url: None,
        services: Vec::new(),
    };
    c.execute(
        "INSERT INTO devices (id, user_id, kind, endpoint_id, name, platform, token_hash, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            device.id,
            device.user_id,
            kind_text(kind),
            endpoint.to_string(),
            device.name,
            device.platform,
            token_hash,
            now
        ],
    )
    .map_err(|e| conflict_on_unique(e, "this endpoint key is already registered"))?;
    Ok(device)
}

pub fn by_id(c: &Connection, id: &str) -> Result<Option<Device>> {
    Ok(c.query_row(
        &format!("SELECT {COLUMNS} FROM devices WHERE id = ?1"),
        [id],
        from_row,
    )
    .optional()?)
}

pub fn by_endpoint(c: &Connection, endpoint: &EndpointKey) -> Result<Option<Device>> {
    Ok(c.query_row(
        &format!("SELECT {COLUMNS} FROM devices WHERE endpoint_id = ?1"),
        [endpoint.to_string()],
        from_row,
    )
    .optional()?)
}

/// The node holding this bearer token.
pub fn node_by_token_hash(c: &Connection, token_hash: &str) -> Result<Option<Device>> {
    Ok(c.query_row(
        &format!("SELECT {COLUMNS} FROM devices WHERE token_hash = ?1 AND kind = 'node'"),
        [token_hash],
        from_row,
    )
    .optional()?)
}

pub fn list_for_user(c: &Connection, user_id: &str) -> Result<Vec<Device>> {
    let mut statement = c.prepare(&format!(
        "SELECT {COLUMNS} FROM devices WHERE user_id = ?1 ORDER BY created_at, id"
    ))?;
    let devices = statement
        .query_map([user_id], from_row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(devices)
}

pub fn list_by_kind(c: &Connection, user_id: &str, kind: DeviceKind) -> Result<Vec<Device>> {
    let mut statement = c.prepare(&format!(
        "SELECT {COLUMNS} FROM devices WHERE user_id = ?1 AND kind = ?2 ORDER BY created_at, id"
    ))?;
    let devices = statement
        .query_map(params![user_id, kind_text(kind)], from_row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(devices)
}

pub fn set_token_hash(c: &Connection, id: &str, token_hash: &str) -> Result<()> {
    c.execute(
        "UPDATE devices SET token_hash = ?2 WHERE id = ?1",
        params![id, token_hash],
    )?;
    Ok(())
}

/// Records a node's sync: when, its home relay and its services.
pub fn record_sync(
    c: &Connection,
    id: &str,
    relay_url: Option<&str>,
    backup: Option<&str>,
    services: &[ServiceInfo],
    now: u64,
) -> Result<()> {
    let tx = c.unchecked_transaction()?;
    tx.execute(
        "UPDATE devices SET last_seen_at = ?2, relay_url = ?3, services_json = ?4 WHERE id = ?1",
        params![
            id,
            now,
            relay_url,
            serde_json::to_string(services).map_err(Error::internal)?
        ],
    )?;
    if let Some(url) = backup {
        tx.execute(
            "INSERT INTO node_backup_relays(node_id, url) VALUES (?1, ?2)
                    ON CONFLICT(node_id) DO UPDATE SET url=excluded.url WHERE url<>excluded.url",
            params![id, url],
        )?;
    } else {
        tx.execute("DELETE FROM node_backup_relays WHERE node_id=?1", [id])?;
    }
    tx.commit()?;
    Ok(())
}

pub fn backup_relay(c: &Connection, id: &str) -> Result<Option<String>> {
    Ok(c.query_row(
        "SELECT url FROM node_backup_relays WHERE node_id=?1",
        [id],
        |row| row.get(0),
    )
    .optional()?)
}

pub fn touch(c: &Connection, id: &str, now: u64) -> Result<()> {
    c.execute(
        "UPDATE devices SET last_seen_at = ?2 WHERE id = ?1",
        params![id, now],
    )?;
    Ok(())
}

pub fn delete(c: &Connection, id: &str) -> Result<()> {
    c.execute("DELETE FROM devices WHERE id = ?1", [id])?;
    Ok(())
}
