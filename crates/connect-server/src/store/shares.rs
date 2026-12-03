//! Shares: an owner lets another account reach some services of one node.

use palveni_connect_proto::ServiceScope;
use palveni_connect_proto::api::ShareView;
use rusqlite::{Connection, OptionalExtension, Row, params};

use crate::error::{Error, Result};
use crate::store::new_id;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Share {
    pub id: String,
    pub node_id: String,
    pub grantee_id: String,
    pub services: ServiceScope,
    pub created_at: u64,
    pub expires_at: Option<u64>,
}

impl Share {
    pub fn view(&self, grantee_name: &str) -> ShareView {
        ShareView {
            id: self.id.clone(),
            node_id: self.node_id.clone(),
            grantee_id: self.grantee_id.clone(),
            grantee_name: grantee_name.to_owned(),
            services: self.services.clone(),
            created_at: self.created_at,
            expires_at: self.expires_at,
        }
    }

    pub fn is_active(&self, now: u64) -> bool {
        self.expires_at.is_none_or(|at| at > now)
    }
}

const COLUMNS: &str = "id, node_id, grantee_user_id, services_json, created_at, expires_at";

fn from_row(row: &Row<'_>) -> rusqlite::Result<Share> {
    let services: String = row.get(3)?;
    let services: ServiceScope = serde_json::from_str(&services).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(3, rusqlite::types::Type::Text, e.into())
    })?;
    Ok(Share {
        id: row.get(0)?,
        node_id: row.get(1)?,
        grantee_id: row.get(2)?,
        services,
        created_at: row.get(4)?,
        expires_at: row.get(5)?,
    })
}

/// Creates the share or replaces the scope and expiry of an existing one.
pub fn upsert(
    c: &Connection,
    node_id: &str,
    grantee_id: &str,
    services: &ServiceScope,
    expires_at: Option<u64>,
    now: u64,
) -> Result<Share> {
    let services_json = serde_json::to_string(services).map_err(Error::internal)?;
    c.execute(
        "INSERT INTO shares (id, node_id, grantee_user_id, services_json, created_at, expires_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT (node_id, grantee_user_id)
         DO UPDATE SET services_json = excluded.services_json, expires_at = excluded.expires_at",
        params![
            new_id("s"),
            node_id,
            grantee_id,
            services_json,
            now,
            expires_at
        ],
    )?;
    c.query_row(
        &format!("SELECT {COLUMNS} FROM shares WHERE node_id = ?1 AND grantee_user_id = ?2"),
        params![node_id, grantee_id],
        from_row,
    )
    .map_err(Error::from)
}

pub fn by_id(c: &Connection, id: &str) -> Result<Option<Share>> {
    Ok(c.query_row(
        &format!("SELECT {COLUMNS} FROM shares WHERE id = ?1"),
        [id],
        from_row,
    )
    .optional()?)
}

/// The grantee's share of a node, if one exists and has not expired.
pub fn active_for(
    c: &Connection,
    node_id: &str,
    grantee_id: &str,
    now: u64,
) -> Result<Option<Share>> {
    Ok(c.query_row(
        &format!(
            "SELECT {COLUMNS} FROM shares
             WHERE node_id = ?1 AND grantee_user_id = ?2
               AND (expires_at IS NULL OR expires_at > ?3)"
        ),
        params![node_id, grantee_id, now],
        from_row,
    )
    .optional()?)
}

/// Shares of a node, with each grantee's username.
pub fn list_for_node(c: &Connection, node_id: &str) -> Result<Vec<(Share, String)>> {
    let mut statement = c.prepare(
        "SELECT s.id, s.node_id, s.grantee_user_id, s.services_json, s.created_at, s.expires_at,
                u.username
         FROM shares s JOIN users u ON u.id = s.grantee_user_id
         WHERE s.node_id = ?1 ORDER BY s.created_at, s.id",
    )?;
    let shares = statement
        .query_map([node_id], |row| {
            Ok((from_row(row)?, row.get::<_, String>(6)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(shares)
}

/// Active shares held by a user.
pub fn active_for_grantee(c: &Connection, grantee_id: &str, now: u64) -> Result<Vec<Share>> {
    let mut statement = c.prepare(&format!(
        "SELECT {COLUMNS} FROM shares
         WHERE grantee_user_id = ?1 AND (expires_at IS NULL OR expires_at > ?2)
         ORDER BY created_at, id"
    ))?;
    let shares = statement
        .query_map(params![grantee_id, now], from_row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(shares)
}

/// Every share of a node, active or expired.
pub fn grantees_of_node(c: &Connection, node_id: &str) -> Result<Vec<String>> {
    let mut statement = c.prepare("SELECT grantee_user_id FROM shares WHERE node_id = ?1")?;
    let grantees = statement
        .query_map([node_id], |row| row.get(0))?
        .collect::<rusqlite::Result<Vec<String>>>()?;
    Ok(grantees)
}

pub fn delete(c: &Connection, id: &str) -> Result<()> {
    c.execute("DELETE FROM shares WHERE id = ?1", [id])?;
    Ok(())
}
