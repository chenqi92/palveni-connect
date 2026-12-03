//! Revocation feed for nodes.
//!
//! When access ends (device removed, share withdrawn or narrowed, account
//! disabled) the server appends one row per (node, client key). Each node
//! pulls its rows on every sync, closes matching tunnels and refuses grants
//! issued before the revocation. Rows older than a day are pruned: by then
//! every grant they could refer to has expired.

use palveni_connect_proto::EndpointKey;
use palveni_connect_proto::api::Revocation;
use palveni_connect_proto::time::unix_now;
use rusqlite::{Connection, params};

use crate::error::Result;

const MAX_BATCH: i64 = 500;
pub const RETENTION_SECS: u64 = 24 * 3600;

/// Records that `client` lost access to `node_id`.
///
/// One row per (node, client): a newer revocation replaces the older one, so
/// churn cannot grow a node's feed without bound. The time is taken now,
/// inside the write, so it is never earlier than a grant committed before
/// this revocation (`now` is kept when later, for tests).
pub fn record(c: &Connection, node_id: &str, client: &EndpointKey, now: u64) -> Result<()> {
    let client = client.to_string();
    c.execute(
        "DELETE FROM revocations WHERE node_id = ?1 AND client_endpoint_id = ?2",
        params![node_id, client],
    )?;
    c.execute(
        "INSERT INTO revocations (node_id, client_endpoint_id, created_at) VALUES (?1, ?2, ?3)",
        params![node_id, client, now.max(unix_now())],
    )?;
    Ok(())
}

/// Revocations for `node_id` after `cursor`, the cursor to send next time,
/// and whether more are waiting.
pub fn since(c: &Connection, node_id: &str, cursor: u64) -> Result<(Vec<Revocation>, u64, bool)> {
    let mut statement = c.prepare(
        "SELECT seq, client_endpoint_id, created_at FROM revocations
         WHERE node_id = ?1 AND seq > ?2 ORDER BY seq LIMIT ?3",
    )?;
    let mut next = cursor;
    let mut count = 0i64;
    let mut revocations = Vec::new();
    let rows = statement.query_map(params![node_id, cursor, MAX_BATCH], |row| {
        Ok((
            row.get::<_, u64>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, u64>(2)?,
        ))
    })?;
    for row in rows {
        let (seq, client, revoked_at) = row?;
        count += 1;
        next = next.max(seq);
        // A malformed key cannot match a tunnel; skip it rather than fail the sync.
        if let Ok(client) = client.parse() {
            revocations.push(Revocation { client, revoked_at });
        }
    }
    Ok((revocations, next, count >= MAX_BATCH))
}

pub fn prune(c: &Connection, now: u64) -> Result<usize> {
    Ok(c.execute(
        "DELETE FROM revocations WHERE created_at < ?1",
        [now.saturating_sub(RETENTION_SECS)],
    )?)
}
